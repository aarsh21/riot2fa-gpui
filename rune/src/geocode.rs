use std::time::Duration;

use serde_json::Value;

pub fn parse_reverse(data: &Value) -> Option<String> {
    let address = data.get("address")?;
    let get = |key: &str| {
        address
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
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

pub fn reverse_geocode(lat: &str, lon: &str) -> Option<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?;
    let resp = client
        .get("https://nominatim.openstreetmap.org/reverse")
        .query(&[
            ("lat", lat),
            ("lon", lon),
            ("format", "json"),
            ("zoom", "10"),
        ])
        .header("User-Agent", "Riot2FA-Desktop/1.0")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data: Value = resp.json().ok()?;
    parse_reverse(&data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_city_and_country() {
        let data = json!({"address": {"city": "Mumbai", "country": "India"}});
        assert_eq!(parse_reverse(&data).as_deref(), Some("Mumbai, India"));
    }

    #[test]
    fn falls_back_through_place_fields() {
        let town = json!({"address": {"town": "Panaji", "country": "India"}});
        assert_eq!(parse_reverse(&town).as_deref(), Some("Panaji, India"));
        let state = json!({"address": {"state": "Goa", "country": "India"}});
        assert_eq!(parse_reverse(&state).as_deref(), Some("Goa, India"));
        let city_only = json!({"address": {"city": "Berlin"}});
        assert_eq!(parse_reverse(&city_only).as_deref(), Some("Berlin"));
        assert_eq!(parse_reverse(&json!({"address": {}})), None);
        assert_eq!(parse_reverse(&json!({})), None);
    }
}
