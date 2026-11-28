use super::*;
pub(super) struct AnthropicAdapter;
impl Wire for AnthropicAdapter {
    fn version(&self) -> &'static str {
        "v1/messages; anthropic-version=2023-06-01"
    }
    fn endpoint(&self, _: &Model) -> String {
        "https://api.anthropic.com/v1/messages".into()
    }
    fn auth(&self, r: RequestBuilder, k: &str) -> RequestBuilder {
        r.header("x-api-key", k)
            .header("anthropic-version", "2023-06-01")
    }
    fn request(&self, m: &Model, h: &[Message], tools: &[Definition]) -> Value {
        let messages:Vec<_>=h.iter().map(|msg|match msg{
            Message::Prompt(s)=>json!({"role":"user","content":s}),
            Message::Reply(v)=>json!({"role":"assistant","content":v["content"]}),
            Message::Results(rs)=>{let blocks:Vec<_>=rs.iter().map(|r|{
                let content=if let Some((mime,data))=image(&r.result){json!([{"type":"image","source":{"type":"base64","media_type":mime,"data":data}}])}else{json!(r.result.to_string())};
                json!({"type":"tool_result","tool_use_id":r.call.id,"is_error":r.error,"content":content})
            }).collect();json!({"role":"user","content":blocks})}
        }).collect();
        let funcs: Vec<_> = tools
            .iter()
            .map(|t| json!({"name":t.name,"description":t.description,"input_schema":t.schema}))
            .collect();
        let mut v =
            json!({"model":m.model_id,"max_tokens":m.max_output_tokens,"messages":messages});
        if !funcs.is_empty() {
            v["tools"] = json!(funcs);
        }
        if let Some(t) = m.temperature {
            v["temperature"] = json!(t);
        }
        v
    }
    fn parse(&self, v: &Value) -> Result<Turn> {
        let mut text = String::new();
        let mut calls = Vec::new();
        for b in v["content"]
            .as_array()
            .context("missing Messages content")?
        {
            if b["type"] == "text" {
                text.push_str(b["text"].as_str().context("missing text")?);
            }
            if b["type"] == "tool_use" {
                let id = required(b, "id")?;
                calls.push(Call {
                    id: id.clone(),
                    provider_id: Some(id),
                    name: required(b, "name")?,
                    args: b["input"].clone(),
                });
            }
        }
        let (u, input, output) = reported_usage(Provider::Anthropic, v);
        Ok(Turn {
            text,
            calls,
            usage: u.clone(),
            input,
            output,
            id: v["id"].clone(),
            model: v["model"].clone(),
            reason: v["stop_reason"].clone(),
            accepted: matches!(
                v["stop_reason"].as_str(),
                Some("end_turn" | "tool_use" | "stop_sequence")
            ),
        })
    }
}
