mod dialogs;
mod scenes;
pub mod state;
pub mod style;
mod update;
mod view;

#[cfg(test)]
mod tests;

pub use scenes::SCENES;
pub use state::{on_key, poll, setup, State};
pub use view::view;
