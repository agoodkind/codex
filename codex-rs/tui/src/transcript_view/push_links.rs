//! [ag] Keep lookup results private to the transcript that requested them.
use super::TranscriptView;
use super::command_results::Kind;
use super::command_results::Outcome;
use super::command_results::Part;
use crate::chatwidget::ChatWidget;
use crate::local_settings::LocalSettings;
use crate::tui::FrameRequester;
use codex_app_server_protocol::ThreadItemPayload;
use codex_http_client::HttpClientFactory;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use tokio::sync::mpsc;

mod cache;
mod github;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Branch {
    pub(super) repo: String,
    pub(super) name: String,
    pub(super) known: Option<Review>,
    pub(super) ambiguous: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Review {
    pub(super) url: String,
    pub(super) title: String,
}

impl Review {
    pub(super) fn link(&self) -> Part {
        let number = self.number();
        let label = if self.title.is_empty() {
            format!("PR #{number}")
        } else {
            format!("#{number} {}", self.title)
        };
        Part::Link(label, self.url.clone())
    }

    pub(super) fn number(&self) -> &str {
        self.url.rsplit('/').next().expect("GitHub PR URL")
    }
}

impl Branch {
    fn link(&self) -> Option<Part> {
        if self
            .repo
            .split('/')
            .chain(self.name.split('/'))
            .any(|s| matches!(s, "" | "." | ".."))
        {
            return None;
        }
        let mut url = url::Url::parse("https://github.com").ok()?;
        url.path_segments_mut()
            .ok()?
            .extend(self.repo.split('/'))
            .push("tree")
            .extend(self.name.split('/'));
        Some(Part::Link(self.name.clone(), url.into()))
    }
}

impl ChatWidget {
    pub(crate) fn record_live_push(&mut self, item: &ThreadItemPayload) {
        if let ThreadItemPayload::CommandExecution {
            id,
            command,
            exit_code: Some(0),
            ..
        } = item
            && command.contains("push")
        {
            self.live_pushes.insert(id.clone());
        }
    }
}

#[derive(Clone, Eq, PartialEq, Hash)]
struct Key {
    call: String,
    repo: String,
    branch: String,
}

#[derive(Default)]
pub(super) struct Links {
    context: Option<Context>,
    live: HashSet<String>,
    results: HashMap<Key, Option<Review>>,
}

struct Context {
    root: PathBuf,
    thread: String,
    factory: HttpClientFactory,
    frames: FrameRequester,
    send: mpsc::UnboundedSender<(Key, Review)>,
    receive: mpsc::UnboundedReceiver<(Key, Review)>,
}

impl TranscriptView {
    pub(crate) fn prepare_push_links(&mut self, chat: &mut ChatWidget, settings: &LocalSettings) {
        let Some(thread) = chat.thread_id() else {
            return;
        };
        let links = &mut self.push_links;
        let thread = thread.to_string();
        if links
            .context
            .as_ref()
            .is_none_or(|ctx| ctx.thread != thread)
        {
            let (send, receive) = mpsc::unbounded_channel();
            *links = Links::default();
            links.context = Some(Context {
                root: settings
                    .codex_home
                    .join("cache/github-pull-requests")
                    .to_path_buf(),
                thread,
                factory: chat.config_ref().http_client_factory(),
                frames: chat.frame_requester(),
                send,
                receive,
            });
        }
        links.live.extend(chat.live_pushes.drain());
        let mut changed = false;
        if let Some(ctx) = &mut links.context {
            while let Ok((key, review)) = ctx.receive.try_recv() {
                links.results.insert(key, Some(review));
                changed = true;
            }
        }
        if changed {
            self.invalidate_turn_details_from(0);
        }
    }
}

impl Links {
    pub(super) fn decorate(&mut self, call: &str, outcome: &mut Outcome) {
        let Some(push) = &mut outcome.push else {
            return;
        };
        let Some(branch) = push.link() else { return };
        if !push.ambiguous
            && let Some(review) = self.resolve(call, push)
        {
            push.known = Some(review.clone());
        }
        let link = if let Some(review) = &push.known {
            let link = review.link();
            outcome
                .parts
                .extend([Part::Text(" ("), link.clone(), Part::Text(")")]);
            link
        } else {
            branch
        };
        outcome.compact = Some(Box::new(Outcome {
            kind: Kind::Push,
            verb: "pushed to",
            parts: vec![link],
            compact: None,
            push: None,
        }));
    }

    fn resolve(&mut self, call: &str, push: &Branch) -> Option<&Review> {
        let ctx = self.context.as_ref()?;
        let key = Key {
            call: call.to_owned(),
            repo: push.repo.clone(),
            branch: push.name.clone(),
        };
        let live = self.live.contains(call);
        let result = self.results.entry(key.clone()).or_insert_with(|| {
            let root = ctx.root.clone();
            let thread = ctx.thread.clone();
            let factory = ctx.factory.clone();
            let frames = ctx.frames.clone();
            let send = ctx.send.clone();
            let known = push.known.clone();
            tokio::spawn(async move {
                let lookup = cache::resolve(&root, &thread, &key, live, known.as_ref(), || {
                    github::lookup(&factory, &key)
                });
                match lookup.await {
                    Ok(Some(review)) if Some(&review) != known.as_ref() => {
                        if send.send((key, review)).is_ok() {
                            frames.schedule_frame();
                        }
                    }
                    Err(error) => tracing::warn!("GitHub push lookup failed: {error}"),
                    _ => {}
                }
            });
            None
        });
        result.as_ref().filter(|review| {
            push.known
                .as_ref()
                .is_none_or(|known| known.url == review.url && known.title.is_empty())
        })
    }
}
