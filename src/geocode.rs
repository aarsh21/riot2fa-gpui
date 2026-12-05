//! Reverse geocoding for login-attempt locations, via OpenStreetMap Nominatim.
//! Port of `reverse_geocode` in the original `mfa_prompt_dialog.py`.

use serde_json::Value;

/// Resolve coordinates to "City, Country". Returns None when nothing is found.
pub fn reverse_geocode(lat: &str, lon: &str) -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .build()
        .ok()?;
    let resp = client
        .get("https://nominatim.openstreetmap.org/reverse")
        .query(&[("lat", lat), ("lon", lon), ("format", "json"), ("zoom", "10")])
        .header("User-Agent", "Riot2FA-Desktop/1.0")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data: Value = resp.json().ok()?;
    let addr = data.get("address")?;
    let get = |k: &str| addr.get(k).and_then(Value::as_str);
    let city = get("city")
        .or_else(|| get("town"))
        .or_else(|| get("village"))
        .or_else(|| get("county"))
        .or_else(|| get("state"));
    let country = get("country");
    let parts: Vec<&str> = [city, country].into_iter().flatten().collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}
