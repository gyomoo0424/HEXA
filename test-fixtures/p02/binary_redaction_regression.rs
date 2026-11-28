#[tokio::test]
async fn p02_non_utf8_echo_masked_before_storage() {
    let server=MockServer::start().await;
    let key=format!("fixture-{}",uuid::Uuid::new_v4());
    let mut body=vec![0xff,0];body.extend_from_slice(key.as_bytes());
    Mock::given(method("POST")).respond_with(ResponseTemplate::new(401).set_body_bytes(body)).mount(&server).await;
    let model=toml::from_str(include_str!("../../models/openai.toml")).unwrap();
    let mut rest=Rest {wire:Box::new(openai::OpenAIAdapter),http:Client::builder().no_proxy().build().unwrap(),
        endpoint:server.uri(),model,key:key.clone()};
    let packet=rest.send(&json!({})).await.unwrap();
    assert!(!packet.body.windows(key.len()).any(|part|part==key.as_bytes()),"response still contains synthetic credential bytes");
}
