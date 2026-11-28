use super::*;
pub(super) struct GeminiAdapter;
impl Wire for GeminiAdapter {
    fn version(&self) -> &'static str {
        "v1beta/generateContent"
    }
    fn endpoint(&self, m: &Model) -> String {
        format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            m.model_id
        )
    }
    fn auth(&self, r: RequestBuilder, k: &str) -> RequestBuilder {
        r.header("x-goog-api-key", k)
    }
    fn request(&self, m: &Model, h: &[Message], tools: &[Definition]) -> Value {
        let contents:Vec<_>=h.iter().map(|msg|match msg{
            Message::Prompt(s)=>json!({"role":"user","parts":[{"text":s}]}),
            Message::Reply(v)=>v["candidates"][0]["content"].clone(),
            Message::Results(rs)=>{let parts:Vec<_>=rs.iter().map(|r|{
                let mut f=json!({"name":r.call.name,"response":if r.error{json!({"error":r.result})}else{json!({"output":r.result})}});
                if let Some(id)=&r.call.provider_id{f["id"]=json!(id);}
                if let Some((mime,data))=image(&r.result){f["parts"]=json!([{"inlineData":{"mimeType":mime,"data":data}}]);f["response"]=json!({"output":"image attached"});}
                json!({"functionResponse":f})
            }).collect();json!({"role":"user","parts":parts})}
        }).collect();
        let mut v =
            json!({"contents":contents,"generationConfig":{"maxOutputTokens":m.max_output_tokens}});
        if let Some(t) = m.temperature {
            v["generationConfig"]["temperature"] = json!(t);
        }
        if !tools.is_empty() {
            let funcs:Vec<_>=tools.iter().map(|t|json!({"name":t.name,"description":t.description,"parametersJsonSchema":t.schema})).collect();
            v["tools"] = json!([{"functionDeclarations":funcs}]);
        }
        v
    }
    fn parse(&self, v: &Value) -> Result<Turn> {
        let c = &v["candidates"][0];
        let mut text = String::new();
        let mut calls = Vec::new();
        for (i, p) in c["content"]["parts"]
            .as_array()
            .context("missing candidate parts")?
            .iter()
            .enumerate()
        {
            if p["thought"] != true
                && let Some(s) = p["text"].as_str()
            {
                text.push_str(s);
            }
            if let Some(f) = p.get("functionCall") {
                let remote = f["id"].as_str().map(str::to_owned);
                calls.push(Call {
                    id: remote.clone().unwrap_or_else(|| format!("part-{i}")),
                    provider_id: remote,
                    name: required(f, "name")?,
                    args: f.get("args").cloned().unwrap_or(json!({})),
                });
            }
        }
        let (u, input, output) = reported_usage(Provider::Gemini, v);
        Ok(Turn {
            text,
            calls,
            usage: u.clone(),
            input,
            output,
            id: v["responseId"].clone(),
            model: v["modelVersion"].clone(),
            reason: c["finishReason"].clone(),
            accepted: c["finishReason"] == "STOP",
        })
    }
}
