//! Weather for the city in settings, from Open-Meteo (no account or key). GNOME's version read
//! GNOME Weather's location; COSMIC has no weather service, so the city is a Nublet setting.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Hour {
    pub time: String,
    pub icon: &'static str,
    pub temp: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub icon: &'static str,
    pub temp: String,
    pub summary: String,
    pub location: String,
    pub hours: Vec<Hour>,
}

const FORECAST_HOURS: usize = 5;

/// WMO weather code to a GNOME-style symbolic icon and summary.
fn describe(code: i64, day: bool) -> (&'static str, &'static str) {
    let (icon_day, icon_night, text) = match code {
        0 => ("weather-clear-symbolic", "weather-clear-night-symbolic", "Clear sky"),
        1 => ("weather-few-clouds-symbolic", "weather-few-clouds-night-symbolic", "Mainly clear"),
        2 => ("weather-few-clouds-symbolic", "weather-few-clouds-night-symbolic", "Partly cloudy"),
        3 => ("weather-overcast-symbolic", "weather-overcast-symbolic", "Overcast"),
        45 | 48 => ("weather-fog-symbolic", "weather-fog-symbolic", "Fog"),
        51..=57 => ("weather-showers-scattered-symbolic", "weather-showers-scattered-symbolic", "Drizzle"),
        61..=67 | 80..=82 => ("weather-showers-symbolic", "weather-showers-symbolic", "Rain"),
        71..=77 | 85 | 86 => ("weather-snow-symbolic", "weather-snow-symbolic", "Snow"),
        95..=99 => ("weather-storm-symbolic", "weather-storm-symbolic", "Thunderstorm"),
        _ => ("weather-severe-alert-symbolic", "weather-severe-alert-symbolic", "Unknown"),
    };
    (if day { icon_day } else { icon_night }, text)
}

fn degrees(value: f64, fahrenheit: bool) -> String {
    format!("{}°{}", value.round() as i64, if fahrenheit { "F" } else { "C" })
}

pub async fn fetch(city: String, fahrenheit: bool) -> Result<Report, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("Nublet")
        .build()
        .map_err(|e| e.to_string())?;
    let geo: Value = client
        .get("https://geocoding-api.open-meteo.com/v1/search")
        .query(&[("name", city.as_str()), ("count", "1"), ("format", "json")])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let place = geo["results"].get(0).ok_or_else(|| format!("Couldn't find {city}."))?;
    let (lat, lon) = (place["latitude"].as_f64().unwrap_or(0.0), place["longitude"].as_f64().unwrap_or(0.0));
    let location = place["name"].as_str().unwrap_or(&city).to_string();

    let unit = if fahrenheit { "fahrenheit" } else { "celsius" };
    let data: Value = client
        .get("https://api.open-meteo.com/v1/forecast")
        .query(&[
            ("latitude", lat.to_string()),
            ("longitude", lon.to_string()),
            ("current", "temperature_2m,weather_code,is_day".into()),
            ("hourly", "temperature_2m,weather_code,is_day".into()),
            ("forecast_hours", "7".into()),
            ("timezone", "auto".into()),
            ("temperature_unit", unit.into()),
        ])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let current = &data["current"];
    let (icon, summary) = describe(current["weather_code"].as_i64().unwrap_or(-1), current["is_day"].as_i64() != Some(0));
    let now = current["time"].as_str().unwrap_or("").to_string();
    let hourly = &data["hourly"];
    let mut hours = Vec::new();
    if let (Some(times), Some(temps), Some(codes)) =
        (hourly["time"].as_array(), hourly["temperature_2m"].as_array(), hourly["weather_code"].as_array())
    {
        for (i, time) in times.iter().enumerate() {
            let time = time.as_str().unwrap_or("");
            if time <= now.as_str() {
                continue;
            }
            let day = hourly["is_day"][i].as_i64() != Some(0);
            hours.push(Hour {
                time: time.rsplit('T').next().unwrap_or(time).to_string(),
                icon: describe(codes.get(i).and_then(Value::as_i64).unwrap_or(-1), day).0,
                temp: degrees(temps.get(i).and_then(Value::as_f64).unwrap_or(0.0), fahrenheit),
            });
            if hours.len() >= FORECAST_HOURS {
                break;
            }
        }
    }
    Ok(Report {
        icon,
        temp: degrees(current["temperature_2m"].as_f64().unwrap_or(0.0), fahrenheit),
        summary: summary.into(),
        location,
        hours,
    })
}
