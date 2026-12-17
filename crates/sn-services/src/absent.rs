use serde_json::Value;

pub fn keep_absent(body: &mut Value, current: &Value, fields: &[&str]) {
    let (Some(body), Some(current)) = (body.as_object_mut(), current.as_object()) else {
        return;
    };
    for field in fields {
        if let (false, Some(value)) = (body.contains_key(*field), current.get(*field)) {
            body.insert((*field).to_string(), value.clone());
        }
    }
}

pub(crate) fn keep_in_blocks(blocks: &mut [Value], current: &Value, fields: &[(&str, &[&str])]) {
    let Some(current) = current.as_array() else {
        return;
    };
    for block in blocks {
        let kind = block.get("kind").cloned();
        let Some((_, names)) = fields
            .iter()
            .find(|(name, _)| kind.as_ref().and_then(Value::as_str) == Some(*name))
        else {
            continue;
        };
        if let Some(now) = current.iter().find(|now| now.get("kind") == kind.as_ref()) {
            keep_absent(block, now, names);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn поле_которого_нет_в_запросе_остаётся_прежним_а_присланное_меняется() {
        let current = json!({ "new": true, "old": true });
        let mut absent = json!({ "old": false });
        keep_absent(&mut absent, &current, &["new"]);
        assert_eq!(absent, json!({ "old": false, "new": true }));
        for value in [json!(false), json!(null)] {
            let mut sent = json!({ "new": value });
            keep_absent(&mut sent, &current, &["new"]);
            assert_eq!(sent, json!({ "new": value }));
        }
        let mut unset = json!({});
        keep_absent(&mut unset, &json!({}), &["new"]);
        assert_eq!(unset, json!({}));
    }
}
