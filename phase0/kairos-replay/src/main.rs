// SPDX-License-Identifier: AGPL-3.0-only
use std::io::{self, Read};

use kairos_core::credit::credit_v9;
use kairos_core::event::Event;

fn replay(input: &str) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let events: Vec<Event> = serde_json::from_str(input)?;
    Ok(serde_json::to_string(&credit_v9(&events))?)
}

fn main() {
    let mut input = String::new();
    if let Err(error) = io::stdin().read_to_string(&mut input).and_then(|_| {
        replay(&input).map(|output| println!("{output}")).map_err(|error| {
            io::Error::new(io::ErrorKind::InvalidData, error)
        })
    }) {
        eprintln!("{error}");
        std::process::exit(2);
    }
}

#[cfg(test)]
mod tests {
    use kairos_core::credit::{total_credit_secs, CreditClass};
    use kairos_core::event::{Class, Kind};

    use super::*;

    #[test]
    fn direct_v9_matches_editor_presence_fixture() {
        let mut events = vec![Event::new(0.0, Some("example/project".into()), Kind::Focus {
            class: Class::Editor,
            app: None,
        })];
        events.extend((1..=3).map(|minute| {
            Event::new(minute as f64 * 60.0, None, Kind::Present { input: None })
        }));
        let credit = credit_v9(&events);
        assert_eq!(total_credit_secs(&credit), 180.0);
        assert!(credit.iter().all(|span| span.class == CreditClass::Editing));
    }

    #[test]
    fn json_runner_uses_upstream_event_schema() {
        let input = r#"[
            {"v":1,"ts":0,"project":"example/project","kind":"focus","class":"editor","prev":"","hash":""},
            {"v":1,"ts":60,"kind":"present","prev":"","hash":""}
        ]"#;
        let output = replay(input).expect("fixture replays");
        assert!(output.contains("\"start\":0.0"));
        assert!(output.contains("\"end\":60.0"));
        assert!(output.contains("\"class\":\"editing\""));
    }

    #[test]
    fn malformed_input_fails_closed() {
        assert!(replay("not json").is_err());
        assert!(replay("[]").expect("empty events replay").eq("[]"));
    }

    #[test]
    fn reordered_and_duplicate_events_match_sorted_input() {
        let sorted = vec![
            Event::new(0.0, Some("example/project".into()), Kind::Focus { class: Class::Editor, app: None }),
            Event::new(60.0, None, Kind::Present { input: None }),
            Event::new(120.0, None, Kind::Present { input: None }),
            Event::new(180.0, None, Kind::Present { input: None }),
        ];
        let reordered = vec![sorted[2].clone(), sorted[0].clone(), sorted[3].clone(), sorted[1].clone(), sorted[1].clone()];
        assert_eq!(credit_v9(&reordered), credit_v9(&sorted));
        assert_eq!(total_credit_secs(&credit_v9(&reordered)), 180.0);
    }

    #[test]
    fn bridge_limit_is_exactly_180_seconds() {
        let at_limit = vec![
            Event::new(0.0, Some("example/project".into()), Kind::Focus { class: Class::Terminal, app: None }),
            Event::new(60.0, None, Kind::Present { input: None }),
            Event::new(120.0, None, Kind::Present { input: None }),
            Event::new(360.0, None, Kind::Present { input: None }),
        ];
        let credit = credit_v9(&at_limit);
        assert_eq!(credit.iter().filter(|span| span.class == CreditClass::Bridge).map(|span| span.end - span.start).sum::<f64>(), 180.0);
        assert_eq!(total_credit_secs(&credit), 360.0);

        let mut above_limit = at_limit;
        above_limit[3] = Event::new(420.000001, None, Kind::Present { input: None });
        let credit = credit_v9(&above_limit);
        assert!(credit.iter().all(|span| span.class != CreditClass::Bridge));
        assert_eq!(total_credit_secs(&credit), 180.0);
    }

    #[test]
    fn pause_inside_a_gap_prevents_bridging() {
        let events = vec![
            Event::new(0.0, Some("example/project".into()), Kind::Focus { class: Class::Terminal, app: None }),
            Event::new(60.0, None, Kind::Present { input: None }),
            Event::new(120.0, None, Kind::Present { input: None }),
            Event::new(150.0, None, Kind::Pause { until: 200.0 }),
            Event::new(300.0, None, Kind::Present { input: None }),
        ];
        let credit = credit_v9(&events);
        assert!(credit.iter().all(|span| span.class != CreditClass::Bridge && span.class != CreditClass::Trip));
        assert_eq!(total_credit_secs(&credit), 180.0);
    }
}
