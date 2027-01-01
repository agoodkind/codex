pub(super) fn finalize_voice(voice: &mut crate::cli_restart::VoiceReplay) {
    // The replacement cannot receive the end of a caption from a closed call.
    for record in voice
        .captions
        .values_mut()
        .flatten()
        .filter(|record| !record.complete)
    {
        record.text.push('…');
        record.complete = true;
    }
}
