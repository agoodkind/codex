use super::*;

struct Buffer(Vec<u8>);

impl Storage for Buffer {
    type Images = Vec<u8>;
    const MAX_BYTES: u64 = 4;

    fn create() -> io::Result<Self> {
        Ok(Self(Vec::new()))
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    fn stage(&mut self, content: Content) -> anyhow::Result<Self::Images> {
        ensure!(
            matches!(content, Content::Image("image/png")),
            "expected a PNG"
        );
        Ok(std::mem::take(&mut self.0))
    }
}

fn send(
    session: &mut Session<Buffer>,
    frame: &[u8],
    out: &mut Vec<u8>,
) -> io::Result<Outcome<Vec<u8>>> {
    session.handle(frame, true, &mut |reply| {
        out.extend_from_slice(reply);
        Ok(())
    })
}

#[test]
fn ag_split_offers_and_base64_wait_for_the_final_empty_response() -> io::Result<()> {
    let mut session = Session::default();
    let mut out = Vec::new();
    send(
        &mut session,
        b"t=M:o=3:x=9:y=4:m=1;text/plain image/p",
        &mut out,
    )?;
    assert_eq!(session.position(b"m=0;ng"), Some((9, 4)));
    assert!(matches!(
        send(&mut session, b"m=0;ng", &mut out)?,
        Outcome::Started
    ));
    assert_eq!(out, b"\x1b]72;t=r:x=2\x1b\\");
    out.clear();
    for frame in [&b"t=r:x=2:m=1;Y"[..], b"m=1;WJjZ", b"m=0;A=="] {
        assert!(matches!(
            send(&mut session, frame, &mut out)?,
            Outcome::Pending
        ));
    }
    let Outcome::Images(bytes) = send(&mut session, b"t=r:x=2", &mut out)? else {
        panic!("the empty response should finish the image");
    };
    assert_eq!(bytes, b"abcd");
    assert!(out.is_empty());
    session.finish(true, &mut |reply| {
        out.extend_from_slice(reply);
        Ok(())
    })?;
    assert_eq!(out, b"\x1b]72;t=r:o=1\x1b\\");
    Ok(())
}

#[test]
fn ag_invalid_transfers_cancel_once_and_ignore_late_data() -> io::Result<()> {
    let oversized = format!("t=r:x=1;{}", "a".repeat(MAX_PACKET_BYTES + 1));
    for frame in [
        &b"t=r:x=2;YQ=="[..],
        b"t=r:x=1:X=1;YQ==",
        b"t=r:x=1;YWJjZGU=",
        b"t=r:x=1;???",
        oversized.as_bytes(),
        &[0xff],
    ] {
        let mut session = Session::default();
        let mut out = Vec::new();
        send(&mut session, b"t=M:o=1:x=2:y=3;image/png", &mut out)?;
        assert!(matches!(
            send(&mut session, frame, &mut out)?,
            Outcome::Error(_)
        ));
        assert!(matches!(
            send(&mut session, b"t=r:x=1", &mut out)?,
            Outcome::Pending
        ));
        assert_eq!(out, b"\x1b]72;t=r:x=1\x1b\\\x1b]72;t=r:o=0\x1b\\");
    }
    Ok(())
}

#[test]
fn ag_terminal_read_failures_discard_the_transfer_without_acknowledgement() -> io::Result<()> {
    let mut session = Session::default();
    let mut out = Vec::new();
    send(&mut session, b"t=M:o=1:x=2:y=3;image/png", &mut out)?;
    out.clear();
    assert!(matches!(
        send(&mut session, b"t=R", &mut out)?,
        Outcome::Error(_)
    ));
    session.finish(false, &mut |_| panic!("unexpected acknowledgement"))?;
    assert!(out.is_empty());
    Ok(())
}

#[test]
fn ag_local_file_lists_reject_remote_paths_and_charge_the_larger_copy() -> anyhow::Result<()> {
    let files = local_files("# ignored\r\nhttps://example.org/a\r\nfile://example.org/b")
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(Result::is_err));
    let mut budget = FileBudget::new(10);
    budget.record(2, 6)?;
    assert!(budget.check(5).is_err());
    budget.record(4, 2)?;
    assert!(budget.record(0, 1).is_err());
    Ok(())
}
