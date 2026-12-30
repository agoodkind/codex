//! [ag] A running chat changes its model only after the server accepts the selection.

use super::*;
use codex_app_server_protocol::ClientRequest;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_running_provider_switch_waits_for_the_target_turn_to_accept() -> Result<()> {
    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let (client, mut commands, _events) = codex_app_server_client::CloudClient::channel(1);
    let mut server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Remote,
    );
    app.bind_test_backend(server.backend_id());
    let thread_id = ThreadId::new();
    let mut session = test_thread_session(thread_id, app.config.cwd.to_path_buf());
    let preset = crate::test_support::TEST_MODEL_PRESETS
        .iter()
        .find(|model| model.show_in_picker && model.model == "gpt-5.5")
        .unwrap()
        .clone();
    session.model = preset.model.clone();
    app.enqueue_primary_thread_session(session, Vec::new())
        .await?;
    app.chat_widget
        .handle_server_notification(turn_started_notification(thread_id, "running"), None);
    let catalog =
        crate::model_catalog::ModelCatalog::new(vec![preset.clone()], Some("openai".into()));
    catalog
        .catalogs
        .insert(Some("work".into()), vec![preset.clone()], None);
    app.chat_widget
        .refresh_retained_model_catalog(std::sync::Arc::new(catalog));

    for accepted in [false, true] {
        let select = app.select_provider_model(
            &mut server,
            "work".into(),
            preset.model.clone(),
            Some(ReasoningEffortConfig::Medium),
        );
        let respond = async {
            let request = commands.recv().await.unwrap();
            let CloudOperation::Request(op) = request.operation else {
                panic!("expected a request")
            };
            let ClientRequest::TurnModelSwitch { params, .. } = *op else {
                panic!("expected a model switch during the turn")
            };
            assert_eq!(params.turn_id, "running");
            assert_eq!(params.settings.thread_id, thread_id.to_string());
            assert_eq!(params.settings.model_provider.as_deref(), Some("work"));
            assert_eq!(params.settings.model.as_ref(), Some(&preset.model));
            assert_eq!(params.settings.effort, Some(ReasoningEffortConfig::Medium));
            assert_eq!(params.settings.service_tier, Some(None));
            if accepted {
                request
                    .response
                    .send(Ok(Ok(serde_json::json!({}))))
                    .unwrap();
            } else {
                request
                    .response
                    .send(Err(std::io::Error::other("key unavailable")))
                    .unwrap();
            }
        };
        tokio::join!(select, respond);
        let expected = if accepted { "work" } else { "openai" };
        assert_eq!(app.chat_widget.config_ref().model_provider_id, expected);
        assert_eq!(app.config.model_provider_id, "openai");
        assert!(commands.try_recv().is_err());
    }
    Ok(())
}
