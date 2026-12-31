use super::*;

// [ag] An update can start after Enter and before the attachment is ready.
#[tokio::test]
async fn ag_handoff_preserves_a_late_image_steer() {
    assert_image_steer_restored(false).await;
}

#[tokio::test]
async fn ag_handoff_preserves_image_steer_after_server_replacement() {
    assert_image_steer_restored(true).await;
}
