use super::*;

#[test]
fn ag_fragmented_reports_preserve_paste_and_input_order() -> io::Result<()> {
    let drop = b"\x1b]72;t=M;image/png\x1b\\";
    let paste = [PASTE, drop, END].concat();
    let bytes = [paste.as_slice(), drop, b"\x1b]72;t=r;data\x07z"].concat();
    for width in 1..=bytes.len() {
        let mut framer = Framer::default();
        let mut input = Vec::new();
        let mut drops = Vec::new();
        for chunk in bytes.chunks(width) {
            framer.decode(chunk, |frame| {
                match frame {
                    Frame::Input(bytes) => input.extend_from_slice(bytes),
                    Frame::Drop(frame) => drops.push((input.len(), frame.to_vec())),
                    _ => panic!("unexpected palette report"),
                }
                Ok(())
            })?;
        }
        assert_eq!(
            drops,
            [
                (paste.len(), b"t=M;image/png".to_vec()),
                (paste.len(), b"t=r;data".to_vec())
            ]
        );
        assert_eq!(input, [paste.as_slice(), b"z"].concat());
        assert!(framer.can_query_palette());
    }
    Ok(())
}

#[test]
fn ag_palette_replies_stay_separate_from_keyboard_events() -> io::Result<()> {
    let bytes = b"\x1b]11;rgb:00/11/22\x07\x1b[?997;2n\x1b[?2031;1$y";
    let mut framer = Framer::default();
    let mut reports = vec![];
    for chunk in bytes.chunks(1) {
        framer.decode(chunk, |frame| {
            match frame {
                Frame::Color { slot, rgb } => {
                    assert_eq!(rgb, b"rgb:00/11/22");
                    reports.push(slot);
                }
                Frame::SchemeChanged => reports.push(0),
                Frame::SchemeReporting(status) => reports.push(status),
                _ => panic!("unexpected input event"),
            }
            Ok(())
        })?;
    }
    assert_eq!(reports, [11, 0, 1]);
    Ok(())
}

#[test]
fn ag_escape_ambiguity_and_partial_reports_expire_independently() -> io::Result<()> {
    let mut framer = Framer::default();
    for (input, timeout, key) in [
        (&b"\x1b"[..], Duration::from_millis(20), Some(Key::Escape)),
        (OSC, Duration::from_millis(20), Some(Key::AltBracket)),
        (b"\x1b]72;", Duration::from_secs(2), None),
    ] {
        framer.decode(input, |_| panic!("partial input must wait"))?;
        assert_eq!(framer.pending(), input);
        assert_eq!(framer.timeout(), Some(timeout));
        assert_eq!(framer.expire(), key);
        assert!(framer.can_query_palette());
    }
    Ok(())
}

#[test]
fn ag_oversized_unterminated_reports_return_to_the_terminal_reader() -> io::Result<()> {
    let mut bytes = b"\x1b]72;".to_vec();
    bytes.resize(MAX_PREFIX, b'a');
    let mut framer = Framer::default();
    framer.decode(&bytes, |_| panic!("the prefix still fits"))?;
    let mut replay = Vec::new();
    framer.decode(b"b", |frame| {
        let Frame::Input(raw) = frame else {
            panic!("missing input");
        };
        replay.extend_from_slice(raw);
        Ok(())
    })?;
    bytes.push(b'b');
    assert_eq!(replay, bytes);
    assert!(framer.pending().is_empty());
    Ok(())
}
