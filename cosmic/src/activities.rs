//! Live activities: what the pill shows, highest priority first. Port of `activities.js`.

use std::collections::HashMap;
use std::time::Instant;

use cosmic::iced::Color;

#[derive(Clone, Debug, PartialEq)]
pub enum Art {
    Placeholder,
    Image(cosmic::iced::widget::image::Handle),
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub id: &'static str,
    pub priority: i32,
    pub icon: Option<&'static str>,
    pub icon_color: Option<Color>,
    /// Small dot-style icon (idle, working and terminal states draw at 8px).
    pub icon_small: bool,
    pub art: Option<Art>,
    pub text: Option<String>,
    pub level: Option<f32>,
    pub badge: Option<String>,
    pub bars: bool,
    pub key: String,
    pub bump: bool,
    pub pop: bool,
    pub until: Option<Instant>,
}

impl Activity {
    pub fn new(id: &'static str, priority: i32) -> Self {
        Self {
            id,
            priority,
            icon: None,
            icon_color: None,
            icon_small: false,
            art: None,
            text: None,
            level: None,
            badge: None,
            bars: false,
            key: String::new(),
            bump: false,
            pop: false,
            until: None,
        }
    }
}

pub fn pick<'a>(activities: &'a HashMap<&'static str, Activity>, now: Instant) -> Option<&'a Activity> {
    let mut best: Option<&Activity> = None;
    for activity in activities.values() {
        if activity.until.is_some_and(|until| until <= now) {
            continue;
        }
        if best.is_none_or(|b| activity.priority > b.priority) {
            best = Some(activity);
        }
    }
    best
}

pub fn next_expiry(activities: &HashMap<&'static str, Activity>, now: Instant) -> Option<Instant> {
    activities.values().filter_map(|a| a.until).filter(|&until| until > now).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn priorities_and_expiry() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut map = HashMap::new();
        map.insert("media", Activity::new("media", 30));
        map.insert("volume", Activity { until: Some(at(1000)), ..Activity::new("volume", 80) });
        map.insert("claude", Activity { until: Some(at(500)), ..Activity::new("claude", 100) });
        assert_eq!(pick(&map, at(400)).unwrap().priority, 100);
        assert_eq!(pick(&map, at(600)).unwrap().priority, 80);
        assert_eq!(pick(&map, at(2000)).unwrap().priority, 30);
        assert!(pick(&HashMap::new(), t0).is_none());
        assert_eq!(next_expiry(&map, at(400)), Some(at(500)));
        assert_eq!(next_expiry(&map, at(1500)), None);
    }
}
