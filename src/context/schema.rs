use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

/// A bounded structural subset. A plan cannot trigger remote schema resolution.
pub fn validate_declaration(schema: &Value, depth: usize) -> Result<()> {
    ensure!(depth <= 16, "output schema nesting exceeds 16");
    let fields = schema
        .as_object()
        .context("output schema must be an object")?;
    for (key, value) in fields {
        match key.as_str() {
            "properties" => {
                for child in value
                    .as_object()
                    .context("properties must be an object")?
                    .values()
                {
                    validate_declaration(child, depth + 1)?;
                }
            }
            "items" => validate_declaration(value, depth + 1)?,
            "additionalProperties" => {
                ensure!(value.is_boolean(), "additionalProperties must be boolean");
            }
            "type" | "required" | "enum" | "const" | "minimum" | "maximum" | "minItems"
            | "maxItems" | "minLength" | "maxLength" => (),
            _ => bail!("unsupported output schema keyword {key}"),
        }
    }
    jsonschema::validator_for(schema)?;
    Ok(())
}
