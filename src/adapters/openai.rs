use super::*;
pub(super) struct OpenAIAdapter;
impl Wire for OpenAIAdapter {
    fn version(&self) -> &'static str {
        "v1/responses"
    }
    fn endpoint(&self, _: &Model) -> String {
        "https://api.openai.com/v1/responses".into()
    }
    fn auth(&self, r: RequestBuilder, k: &str) -> RequestBuilder {
        r.bearer_auth(k)
    }
    fn request(&self, m: &Model, h: &[Message], tools: &[Definition]) -> Value {
        let mut input = Vec::new();
        for msg in h {
            match msg {
                Message::Prompt(s) => input.push(json!({"role":"user","content":s})),
                Message::Reply(v) => {
                    if let Some(items) = v["output"].as_array() {
                        input.extend(items.iter().cloned());
                    }
                }
                Message::Results(results) => {
                    for r in results {
                        let output = if let Some((mime, data)) = image(&r.result) {
                            json!([{"type":"input_image","image_url":format!("data:{mime};base64,{data}")}])
                        } else {
                            json!(r.result.to_string())
                        };
                        input.push(json!({"type":"function_call_output","call_id":r.call.id,"output":output}));
                    }
                }
            }
        }
        let funcs:Vec<_>=tools.iter().map(|t|json!({"type":"function","name":t.name,"description":t.description,"parameters":t.schema,"strict":false})).collect();
        let mut v = json!({"model":m.model_id,"input":input,"store":false,"include":["reasoning.encrypted_content"],"max_output_tokens":m.max_output_tokens,"tools":funcs});
        if let Some(t) = m.temperature {
            v["temperature"] = json!(t);
        }
        if let Some(e) = &m.reasoning_effort {
            v["reasoning"] = json!({"effort":e});
        }
        v
    }
    fn parse(&self, v: &Value) -> Result<Turn> {
        let mut text = String::new();
        let mut calls = Vec::new();
        let mut refused = false;
        for item in v["output"].as_array().context("missing Responses output")? {
            if item["type"] == "function_call" {
                let id = required(item, "call_id")?;
                calls.push(Call {
                    id: id.clone(),
                    provider_id: Some(id),
                    name: required(item, "name")?,
                    args: serde_json::from_str(&required(item, "arguments")?)
                        .context("invalid function arguments")?,
                });
            }
            if item["type"] == "message" {
                for block in item["content"]
                    .as_array()
                    .context("missing message content")?
                {
                    if block["type"] == "output_text" {
                        text.push_str(block["text"].as_str().context("missing output text")?);
                    }
                    if block["type"] == "refusal" {
                        refused = true;
                    }
                }
            }
        }
        let u = &v["usage"];
        Ok(Turn {
            text,
            calls,
            usage: u.clone(),
            input: u["input_tokens"].as_u64(),
            output: u["output_tokens"].as_u64(),
            id: v["id"].clone(),
            model: v["model"].clone(),
            reason: json!({"status":v["status"],"incomplete_details":v["incomplete_details"]}),
            accepted: v["status"] == "completed" && !refused,
        })
    }
}
