//! The user's pointer and keys on a page they watch, as the browser's input events. Positions come as fractions of
//! the page, so the app needn't know its size.
use serde_json::{Value, json};

/// A pointer or key event from the app, as the `Input.*` command and its parameters, on a page of this size.
pub fn command(event: &Value, width: f64, height: f64) -> Option<(&'static str, Value)> {
    let modifiers = event["modifiers"].as_u64().unwrap_or(0);
    match event["type"].as_str()? {
        "pointer" => {
            let at = |k: &str, side: f64| event[k].as_f64().unwrap_or(0.0).clamp(0.0, 1.0) * side;
            let (kind, button) = match event["action"].as_str()? {
                "down" => ("mousePressed", "left"),
                "up" => ("mouseReleased", "left"),
                "move" => ("mouseMoved", "none"),
                "wheel" => ("mouseWheel", "none"),
                _ => return None,
            };
            let mut params = json!({"type": kind, "x": at("x", width), "y": at("y", height), "button": button, "modifiers": modifiers});
            if button == "left" {
                params["clickCount"] = json!(event["clickCount"].as_u64().unwrap_or(1));
            }
            if kind == "mouseWheel" {
                (params["deltaX"], params["deltaY"]) = (json!(event["deltaX"].as_f64().unwrap_or(0.0)), json!(event["deltaY"].as_f64().unwrap_or(0.0)));
            }
            Some(("Input.dispatchMouseEvent", params))
        }
        "key" => {
            let (key, code, text) = (event["key"].as_str()?, event["code"].as_str().unwrap_or(""), event["text"].as_str().unwrap_or(""));
            let mut params = json!({"key": key, "code": code, "modifiers": modifiers});
            match event["action"].as_str()? {
                "char" => (params["type"], params["text"]) = (json!("char"), json!(text)),
                "up" => params["type"] = json!("keyUp"),
                "down" => {
                    params["type"] = json!("rawKeyDown");
                    if let Some(code) = virtual_code(key) {
                        params["windowsVirtualKeyCode"] = json!(code);
                    }
                    // Enter types a line, which a form takes as sending it.
                    if key == "Enter" {
                        (params["type"], params["text"]) = (json!("keyDown"), json!("\r"));
                    }
                    // A page sees Cmd-A as a key only. The browser's own editing commands do the rest.
                    if modifiers & 4 != 0 {
                        let command = match key {
                            "a" => "selectAll",
                            "c" => "copy",
                            "x" => "cut",
                            "v" => "paste",
                            "z" if modifiers & 8 != 0 => "redo",
                            "z" => "undo",
                            _ => "",
                        };
                        if !command.is_empty() {
                            params["commands"] = json!([command]);
                        }
                    }
                }
                _ => return None,
            }
            Some(("Input.dispatchKeyEvent", params))
        }
        _ => None,
    }
}

fn virtual_code(key: &str) -> Option<u32> {
    Some(match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Escape" => 27,
        " " => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Delete" => 46,
        one if one.chars().count() == 1 => {
            let c = one.chars().next()?.to_ascii_uppercase();
            if c.is_ascii_alphanumeric() { c as u32 } else { return None }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_lands_where_it_was_on_the_page() {
        let (method, params) = command(&json!({"type": "pointer", "action": "down", "x": 0.5, "y": 0.25, "clickCount": 2}), 1280.0, 800.0).unwrap();
        assert_eq!(method, "Input.dispatchMouseEvent");
        assert_eq!(params, json!({"type": "mousePressed", "x": 640.0, "y": 200.0, "button": "left", "clickCount": 2, "modifiers": 0}));
        let (_, wheel) = command(&json!({"type": "pointer", "action": "wheel", "x": 2.0, "y": 0.0, "deltaY": 120}), 100.0, 100.0).unwrap();
        assert_eq!((wheel["x"].as_f64(), wheel["deltaY"].as_f64()), (Some(100.0), Some(120.0)));
    }

    #[test]
    fn keys_type_and_edit() {
        let key = |action: &str, key: &str, modifiers: u64| command(&json!({"type": "key", "action": action, "key": key, "code": "", "text": key, "modifiers": modifiers}), 1.0, 1.0).unwrap().1;
        assert_eq!(key("down", "a", 0)["windowsVirtualKeyCode"], 65);
        assert_eq!((key("char", "a", 0)["type"].as_str(), key("char", "a", 0)["text"].as_str()), (Some("char"), Some("a")));
        assert_eq!((key("down", "Enter", 0)["type"].as_str(), key("down", "Enter", 0)["text"].as_str()), (Some("keyDown"), Some("\r")));
        assert_eq!(key("down", "a", 4)["commands"], json!(["selectAll"]));
        assert_eq!(key("down", "z", 4 | 8)["commands"], json!(["redo"]));
        assert!(command(&json!({"type": "nope"}), 1.0, 1.0).is_none());
    }
}
