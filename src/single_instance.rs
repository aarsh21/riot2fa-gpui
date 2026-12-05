//! One running copy of the app per user (port of `single_instance.py`).
//!
//! The Python version uses a Windows named mutex + a `QLocalServer`. Here we use
//! a loopback TCP listener on a per-user port: the first process binds it and
//! listens; a later launch fails to bind, connects, sends "show", and exits,
//! and the running copy raises its window.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender};

/// Port in the dynamic range, derived stably from the username so two users do
/// not collide while the same user's launches do.
fn port_for_user() -> u16 {
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "user".into());
    let mut hash: u32 = 2166136261;
    for b in format!("Riot2FA-{user}").bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    49152 + (hash % 16000) as u16
}

pub struct SingleInstance {
    listener: Option<TcpListener>,
    port: u16,
}

impl SingleInstance {
    pub fn new() -> Self {
        let port = port_for_user();
        let listener = TcpListener::bind(("127.0.0.1", port)).ok();
        Self { listener, port }
    }

    /// True when this process is the first copy.
    pub fn acquire(&self) -> bool {
        self.listener.is_some()
    }

    /// Ask the already-running copy to show itself. Returns true when reached.
    pub fn activate_existing(&self) -> bool {
        if let Ok(mut sock) = TcpStream::connect(("127.0.0.1", self.port)) {
            let _ = sock.write_all(b"show\n");
            let _ = sock.flush();
            true
        } else {
            false
        }
    }

    /// Start listening for activation requests; each one sends `()` on the
    /// returned channel. Consumes the bound listener.
    pub fn listen(&mut self) -> Option<Receiver<()>> {
        let listener = self.listener.take()?;
        let (tx, rx): (Sender<()>, Receiver<()>) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("single-instance".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { continue };
                    let mut buf = [0u8; 16];
                    if let Ok(n) = stream.read(&mut buf) {
                        if buf[..n].windows(4).any(|w| w == b"show") && tx.send(()).is_err() {
                            break;
                        }
                    }
                }
            })
            .ok();
        Some(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_user_port_is_stable_and_in_range() {
        std::env::set_var("USER", "testuser");
        let a = port_for_user();
        let b = port_for_user();
        assert_eq!(a, b);
        assert!(a >= 49152);
    }

    #[test]
    fn second_instance_cannot_acquire_and_can_activate() {
        std::env::set_var("USER", "si-test-unique-1");
        let mut first = SingleInstance::new();
        assert!(first.acquire());
        let rx = first.listen().unwrap();

        let second = SingleInstance::new();
        assert!(!second.acquire(), "second bind should fail while first holds the port");
        assert!(second.activate_existing(), "should reach the running copy");

        // The running copy observes the activation request.
        assert!(rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok());
    }
}
