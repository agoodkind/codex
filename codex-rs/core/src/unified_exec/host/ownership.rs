//! [ag] Rotate a terminal ticket only when the replacement activates the command.

use super::{Link, Ticket, receive, send};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Proposal {
    Legacy(Uuid, u64),
    Transfer {
        nonce: Uuid,
        through: u64,
        generation: u64,
        next: Uuid,
    },
}

impl Proposal {
    pub(super) fn for_ticket(ticket: &Ticket) -> Result<Self> {
        let Some(generation) = ticket.generation else {
            return Ok(Self::Legacy(ticket.nonce, ticket.sequence));
        };
        Ok(Self::Transfer {
            nonce: ticket.nonce,
            through: ticket.sequence,
            generation: generation
                .checked_add(1)
                .context("Terminal generation exhausted")?,
            next: Uuid::new_v4(),
        })
    }

    pub(super) async fn activate(self, link: &mut Link, ticket: &mut Ticket) -> Result<()> {
        if let Self::Transfer {
            generation, next, ..
        } = self
        {
            send(&mut link.writer, &next).await?;
            ticket.nonce = next;
            ticket.generation = Some(generation);
        }
        Ok(())
    }
}

pub(super) async fn accept(
    link: &mut Link,
    ticket: &mut Ticket,
    pending: &mut Option<Vec<u8>>,
) -> Result<()> {
    let proposal: Proposal =
        tokio::time::timeout(std::time::Duration::from_secs(3), receive(&mut link.reader))
            .await??;
    let (nonce, last) = match proposal {
        Proposal::Legacy(nonce, last) => (nonce, last),
        Proposal::Transfer {
            nonce,
            through,
            generation,
            ..
        } => {
            ensure!(
                ticket.generation.and_then(|v| v.checked_add(1)) == Some(generation),
                "Stale terminal generation"
            );
            (nonce, through)
        }
    };
    ensure!(nonce == ticket.nonce, "Stale terminal ticket");
    let advance = last
        .checked_sub(ticket.sequence)
        .context("Stale output receipt")?;
    ensure!(
        advance <= u64::from(pending.is_some()),
        "Invalid output receipt"
    );
    send(&mut link.writer, &true).await?;
    if let Proposal::Transfer {
        generation, next, ..
    } = proposal
    {
        // The client can still abandon a staged attachment during rollback.
        ensure!(
            receive::<Uuid>(&mut link.reader).await? == next,
            "Wrong terminal owner"
        );
        ticket.nonce = next;
        ticket.generation = Some(generation);
    }
    if advance == 1 {
        ticket.sequence = last;
        *pending = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_sandboxing::SandboxType;
    use tokio::net::UnixStream;

    #[tokio::test(start_paused = true)]
    async fn ag_live_owner_changes_twice() -> Result<()> {
        let mut worker = Ticket {
            path: Default::default(),
            nonce: Uuid::new_v4(),
            generation: Some(0),
            guard: None,
            sequence: 0,
            turn: "turn".into(),
            started_ms: 0,
            sandbox: Some(SandboxType::None),
        };
        let mut pending = Some(vec![42]);
        let mut current = worker.clone();
        current.sequence = 1;
        for generation in 1..=2 {
            let previous = current.clone();
            for commit in [false, true] {
                let (server, client) = UnixStream::pair()?;
                let mut server = Link::new(server);
                let proposal = Proposal::for_ticket(&current)?;
                let (result, sent) =
                    tokio::join!(accept(&mut server, &mut worker, &mut pending), async {
                        let mut client = Link::new(client);
                        send(&mut client.writer, &proposal).await?;
                        assert!(receive::<bool>(&mut client.reader).await?);
                        if commit {
                            proposal.activate(&mut client, &mut current).await?;
                        }
                        anyhow::Ok(())
                    });
                sent?;
                if commit {
                    result?;
                } else {
                    assert!(result.is_err());
                    assert_eq!(worker.generation, Some(generation - 1));
                    assert_eq!(pending.is_some(), generation == 1);
                }
            }
            assert_eq!(current.generation, Some(generation));
            assert_eq!(worker.nonce, current.nonce);
            assert!(pending.is_none());
            let (server, client) = UnixStream::pair()?;
            let mut server = Link::new(server);
            let mut client = Link::new(client);
            send(&mut client.writer, &Proposal::for_ticket(&previous)?).await?;
            assert!(
                accept(&mut server, &mut worker, &mut pending)
                    .await
                    .is_err()
            );
            assert_eq!(worker.nonce, current.nonce);
        }
        Ok(())
    }
}
