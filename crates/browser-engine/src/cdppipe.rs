// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{broadcast, oneshot, watch};

#[derive(Debug, Clone)]
pub struct Event {
    pub method: String,
    pub session_id: String,
    pub params: Value,
}

#[derive(Debug, Serialize, Deserialize)]
struct WireMsg {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    params: Option<Value>,
    #[serde(
        default,
        rename = "sessionId",
        skip_serializing_if = "String::is_empty"
    )]
    session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<Value>,
}

pub struct Conn {
    writer: Mutex<Option<File>>,
    next_id: Mutex<u64>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<WireMsg>>>>,
    events: broadcast::Sender<Event>,
    closed: Arc<AtomicBool>,
    close_tx: watch::Sender<bool>,
}

impl Conn {
    pub fn new(w: File, r: File) -> Arc<Self> {
        let (events, _) = broadcast::channel(1024);
        let (close_tx, _) = watch::channel(false);
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<WireMsg>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let close_tx_read = close_tx.clone();
        let conn = Arc::new(Self {
            writer: Mutex::new(Some(w)),
            next_id: Mutex::new(0),
            pending: Arc::clone(&pending),
            events: events.clone(),
            closed: Arc::clone(&closed),
            close_tx,
        });

        thread::Builder::new()
            .name("cdp-pipe-read".into())
            .spawn(move || {
                let mut br = BufReader::new(r);
                let mut buf = Vec::with_capacity(8192);
                loop {
                    buf.clear();
                    match br.read_until(0u8, &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if buf.last() == Some(&0) {
                                buf.pop();
                            }
                            let Ok(msg) = serde_json::from_slice::<WireMsg>(&buf) else {
                                continue;
                            };
                            if let Some(id) = msg.id {
                                let tx = pending.lock().unwrap().remove(&id);
                                if let Some(tx) = tx {
                                    let _ = tx.send(msg);
                                }
                            } else if !msg.method.is_empty() {
                                let _ = events.send(Event {
                                    method: msg.method,
                                    session_id: msg.session_id,
                                    params: msg.params.unwrap_or(Value::Null),
                                });
                            }
                        }
                    }
                }
                closed.store(true, Ordering::SeqCst);
                close_tx_read.send_replace(true);
                pending.lock().unwrap().clear();
            })
            .ok();

        conn
    }

    pub async fn call(
        &self,
        session: &str,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(format!("{method}: pipe closed"));
        }
        let id = {
            let mut n = self.next_id.lock().unwrap();
            *n += 1;
            *n
        };
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let payload = WireMsg {
            id: Some(id),
            method: method.to_string(),
            params,
            session_id: session.to_string(),
            result: None,
            error: None,
        };
        let mut bytes = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;
        bytes.push(0);

        {
            let mut guard = self.writer.lock().unwrap();
            let Some(ref mut w) = *guard else {
                self.pending.lock().unwrap().remove(&id);
                return Err(format!("{method}: pipe closed"));
            };
            if let Err(e) = w.write_all(&bytes).and_then(|_| w.flush()) {
                self.pending.lock().unwrap().remove(&id);
                return Err(e.to_string());
            }
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(msg)) => {
                if let Some(err) = msg.error {
                    Err(format!("{method}: {err}"))
                } else {
                    Ok(msg.result.unwrap_or(Value::Null))
                }
            }
            Ok(Err(_)) => Err(format!("{method}: pipe closed")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(format!("{method}: timeout"))
            }
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub async fn wait_closed(&self) {
        let mut rx = self.close_tx.subscribe();
        while !*rx.borrow_and_update() {
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.close_tx.send_replace(true);
        let _ = self.writer.lock().unwrap().take();
    }
}
