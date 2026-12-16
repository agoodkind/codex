//! [ag] Stop accepting output at the exact sequence captured for the next owner.
use super::super::UnifiedExecError;
use super::super::process::OutputHandles;
use super::super::process_state::ProcessState;
use super::{Event, Link, Request, Ticket, receive, send};
use anyhow::{Result, ensure};
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

type Action = (Request, oneshot::Sender<bool>);

pub(crate) struct Client {
    pub(crate) ticket: Arc<Mutex<Ticket>>,
    pub(crate) detached: CancellationToken,
    pub(crate) activated: CancellationToken,
    pub(crate) ready: CancellationToken,
    actions: mpsc::UnboundedSender<Action>,
}

impl Client {
    pub(crate) fn new(ticket: Ticket) -> (Self, mpsc::UnboundedReceiver<Action>) {
        let (actions, rx) = mpsc::unbounded_channel();
        (
            Self {
                actions,
                ticket: Arc::new(Mutex::new(ticket)),
                activated: CancellationToken::new(),
                ready: CancellationToken::new(),
                detached: CancellationToken::new(),
            },
            rx,
        )
    }
    pub(crate) async fn control(&self, op: Request) -> Result<(), UnifiedExecError> {
        let (tx, rx) = oneshot::channel();
        self.actions
            .send((op, tx))
            .map_err(|_| UnifiedExecError::WriteToStdin)?;
        match rx.await {
            Ok(true) => Ok(()),
            _ => Err(UnifiedExecError::WriteToStdin),
        }
    }
    pub(crate) fn stop(&self) {
        if !self.activated.is_cancelled() {
            self.detached.cancel();
        } else if !self.detached.is_cancelled() {
            let _ = self.actions.send((Request::Stop, oneshot::channel().0));
        }
    }
    pub(crate) fn listen(
        &self,
        link: Link,
        actions: mpsc::UnboundedReceiver<Action>,
        output: OutputHandles,
        events: broadcast::Sender<Vec<u8>>,
        state: watch::Sender<ProcessState>,
    ) -> tokio::task::JoinHandle<()> {
        let ticket = self.ticket.clone();
        let detached = self.detached.clone();
        let activated = self.activated.clone();
        let ready = self.ready.clone();
        tokio::spawn(async move {
            let _close = output.output_closed.clone().drop_guard();
            tokio::select! {
                biased;
                ()=detached.cancelled()=>(),
                result=async {
                    activated.cancelled().await;
                    run(link,actions,ticket,&output,events,&state,ready).await
                }=>{
                    if let Err(error)=result {state.send_modify(|s|s.failed(error.to_string()));}
                }
            }
            output.cancellation_token.cancel();
        })
    }
}

async fn run(
    mut link: Link,
    mut actions: mpsc::UnboundedReceiver<Action>,
    ticket: Arc<Mutex<Ticket>>,
    output: &OutputHandles,
    events: broadcast::Sender<Vec<u8>>,
    state: &watch::Sender<ProcessState>,
    ready: CancellationToken,
) -> Result<()> {
    if let Some(proposal) = link.proposal.take() {
        let mut ticket = ticket.lock().await;
        proposal.activate(&mut link, &mut ticket).await?;
    }
    // The next transfer must capture the new ticket even if the command stays silent.
    ready.cancel();
    let mut reply: Option<oneshot::Sender<bool>> = None;
    loop {
        tokio::select! {
            op=actions.recv(),if reply.is_none()=>{
                let Some((request,tx))=op else {
                    send(&mut link.writer,&Request::Stop).await?;
                    return Ok(())
                };
                send(&mut link.writer,&request).await?;
                reply=Some(tx);
            }
            event=receive::<Event>(&mut link.reader)=>{
                match event? {
                    Event::Output{sequence,data}=>{
                        let mut ticket=ticket.lock().await;
                        ensure!(ticket.sequence+1==sequence,"Unexpected terminal output sequence");
                        output.output_buffer.lock().await.push_chunk(codex_exec_server::ExecOutputStream::Stdout,&data);
                        ticket.sequence=sequence;
                        let _=events.send(data);
                        output.output_notify.notify_waiters();
                        send(&mut link.writer,&Request::Consumed(sequence)).await?;
                    }
                    Event::Reply(ok)=>{
                        if let Some(tx)=reply.take(){let _=tx.send(ok);}
                    }
                    Event::Failed(message)=>anyhow::bail!("{message}"),
                    Event::Denied=>state.send_modify(|s|s.sandbox_denied=true),
                    Event::Exit(code)=>{
                        let _guard=ticket.lock().await;
                        state.send_modify(|s|s.exited(Some(code)));
                        if let Some(tx)=reply.take(){let _=tx.send(false);}
                        send(&mut link.writer,&Request::ExitReceipt).await?;
                        return Ok(())
                    }
                }
            }
        }
    }
}
