use serde_json::{Value, json};

pub const PLAYBACK_NOTES: [u8; 6] = [53, 54, 55, 56, 57, 52];
pub const SCENE_NOTES: [u8; 5] = [82, 83, 84, 85, 86];
pub const FADERS_40: [u16; 8] = [13, 12, 11, 10, 9, 8, 7, 6];
pub const FADERS_20: [u16; 8] = [21, 20, 19, 18, 17, 16, 15, 14];
pub const TRACK_CONTROL: [u16; 4] = [5, 4, 3, 2];
pub const MASTER_PAGE_20: u8 = 16;
pub const MASTER_PAGE_40: u8 = 17;

#[derive(Default)]
pub struct Encoders {
    presets: Option<Value>,
    feature_key: Option<(i64, Option<i64>, String)>,
    attributes: Vec<Value>,
    page: usize,
    pending_attribute: Option<i64>,
    last: [[Option<u8>; 8]; 8],
    recentering: [[bool; 8]; 8],
    recenter: Option<(u8, u8)>,
}

impl Encoders {
    pub fn reset_hardware(&mut self) {
        self.last = [[None; 8]; 8];
        self.last[0] = [Some(64); 8];
        self.recentering = [[false; 8]; 8];
        self.recenter = None;
    }

    pub fn take_recenter(&mut self) -> Option<(u8, u8)> {
        self.recenter.take()
    }

    pub fn update_presets(&mut self, reply: &Value) -> bool {
        let update = &reply["pre"];
        let mut presets = if reply["type"] == "update" {
            let Some(presets) = self.presets.clone() else {
                return false;
            };
            presets
        } else {
            update.clone()
        };
        if !update.is_array() || (reply["type"] == "update" && !merge_update(&mut presets, update))
        {
            return false;
        }
        let selection = |presets: &Value| -> Option<_> {
            let preset = presets.as_array()?.iter().find(|item| item["s"] == true)?;
            let id = preset["i"].as_i64()?;
            if preset["np"].as_str()?.trim().is_empty() {
                return None;
            }
            let features = preset["fea"].as_array()?;
            let feature = features
                .iter()
                .find(|item| item["s"] == true)
                .or(features.first())?;
            let attributes = feature["att"].as_array()?;
            if attributes.iter().any(|item| {
                !item.is_null() && item["n"].as_str().is_none_or(|name| name.trim().is_empty())
            }) {
                return None;
            }
            Some((
                (
                    id,
                    feature["i"].as_i64(),
                    feature["n"].as_str().unwrap_or_default().into(),
                ),
                attributes.clone(),
            ))
        };
        let Some((key, attributes)) = selection(&presets) else {
            self.presets = Some(presets);
            self.attributes.clear();
            return false;
        };
        if self.feature_key.as_ref() != Some(&key) {
            self.pending_attribute = None;
        }
        self.feature_key = Some(key);
        let selected = attributes.iter().position(|item| item["s"] == true);
        if let Some(selected) = selected
            && attributes[selected]["i"]
                .as_i64()
                .is_some_and(|id| Some(id) == self.pending_attribute)
        {
            self.pending_attribute = None;
        }
        if self.pending_attribute.is_none() {
            self.page = selected.unwrap_or(0) / 4;
        }
        self.page = self
            .page
            .min(attributes.len().div_ceil(4).saturating_sub(1));
        self.attributes = attributes;
        self.presets = Some(presets);
        true
    }

    pub fn change_page(&mut self, step: i32, session: i64) -> Option<Value> {
        let next = self.page.saturating_add_signed(step as isize);
        if next == self.page {
            return None;
        }
        let id = self.attributes.get(next * 4)?["i"].as_i64()?;
        self.pending_attribute = Some(id);
        self.page = next;
        Some(
            json!({"requestType":"command","command":format!("ATT {id}"),"session":session,"maxRequests":0}),
        )
    }

    pub fn turn(&mut self, channel: u8, cc: u8, value: u8, session: Option<i64>) -> Option<Value> {
        let index = usize::from(cc - 16);
        let previous = &mut self.last[usize::from(channel)][index];
        let recentering = &mut self.recentering[usize::from(channel)][index];
        let delta = previous.map_or(0, |previous| {
            let base = if *recentering && value.abs_diff(64) <= value.abs_diff(previous) {
                *recentering = false;
                64
            } else {
                previous
            };
            i16::from(value) - i16::from(base)
        });
        *previous = Some(value);
        if !*recentering && (value <= 16 || value >= 111) {
            *recentering = true;
            self.recenter = Some((channel, cc));
        }
        if delta == 0 {
            return None;
        }
        let attribute = self.attributes.get(self.page * 4 + index)?;
        let name = attribute["n"].as_str()?;
        let resolution = attribute["encoder_resolution"]
            .as_u64()
            .filter(|value| matches!(value, 1 | 2))
            .unwrap_or(0);
        Some(
            json!({"requestType":"encoder","name":name,"value":f64::from(delta)*0.15,
            "resolution":resolution,"session":session?,"maxRequests":0}),
        )
    }
}

fn merge_update(target: &mut Value, update: &Value) -> bool {
    match (target, update) {
        (Value::Array(target), Value::Array(update)) if target.len() == update.len() => target
            .iter_mut()
            .zip(update)
            .all(|(target, update)| merge_update(target, update)),
        (Value::Object(target), Value::Object(update)) => {
            if let (Some(old), Some(new)) = (target.get("np"), update.get("np"))
                && old != new
            {
                return false;
            }
            for (key, value) in update {
                if value.is_object() || value.is_array() {
                    if !target
                        .get_mut(key)
                        .is_some_and(|old| merge_update(old, value))
                    {
                        return false;
                    }
                } else {
                    target.insert(key.clone(), value.clone());
                }
            }
            true
        }
        (target, update) if !update.is_object() && !update.is_array() => {
            *target = update.clone();
            true
        }
        _ => false,
    }
}

pub fn preset_request(session: i64, full: bool) -> Value {
    json!({"requestType":"presetTypes","type":if full { "full" } else { "update" },
        "session":session,"maxRequests":1})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoders_follow_the_active_attributes_and_recenter_without_a_false_delta() {
        let attributes: Vec<_> = (0..8)
            .map(|index| json!({"i":index + 10,"n":format!("ATTR{index}"),"s":index == 0}))
            .collect();
        let reply = json!({"type":"full","pre":[
            {"s":true,"i":2,"np":"Position","fea":[{"s":true,"i":1,"att":attributes}]}
        ]});
        let mut encoders = Encoders::default();
        encoders.reset_hardware();
        assert!(encoders.update_presets(&reply));
        let input = encoders.turn(0, 16, 66, Some(42)).unwrap();
        assert_eq!(input["name"], "ATTR0");
        assert_eq!(input["value"], 0.3);
        assert_eq!(input["resolution"], 0);
        assert_eq!(encoders.change_page(1, 42).unwrap()["command"], "ATT 14");
        assert!(encoders.change_page(1, 42).is_none());
        assert_eq!(encoders.turn(0, 16, 67, Some(42)).unwrap()["name"], "ATTR4");

        let mut update_attributes = vec![json!({}); 8];
        update_attributes[0] = json!({"s":false});
        update_attributes[4] = json!({"s":true,"encoder_resolution":2});
        let update = json!({"type":"update","pre":[{"fea":[{"att":update_attributes}]}]});
        assert!(encoders.update_presets(&update));
        let input = encoders.turn(0, 16, 111, Some(42)).unwrap();
        assert_eq!(input["name"], "ATTR4");
        assert_eq!(input["resolution"], 2);
        assert_eq!(encoders.take_recenter(), Some((0, 16)));
        assert!(encoders.turn(0, 16, 64, Some(42)).is_none());
        assert_eq!(encoders.turn(0, 16, 65, Some(42)).unwrap()["value"], 0.15);
        assert_eq!(encoders.change_page(-1, 42).unwrap()["command"], "ATT 10");
    }
}
