use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{
    Message,
    handshake::server::{ErrorResponse, Request, Response},
    http::StatusCode,
    protocol::WebSocketConfig,
};
use tokio_tungstenite::{WebSocketStream, accept_hdr_async_with_config};

pub const PORT: u16 = 8765;
const TIMEOUT: Duration = Duration::from_secs(3);

pub enum Event {
    Connected(u64, String),
    Disconnected(u64),
    Link(oneshot::Sender<Option<u64>>),
    Rejected {
        client: u64,
        id: Option<u64>,
        code: &'static str,
    },
    Command {
        client: u64,
        command: String,
        reply: oneshot::Sender<Result<(), &'static str>>,
    },
}

pub async fn serve(listener: TcpListener, events: mpsc::Sender<Event>) -> std::io::Result<()> {
    let capacity = Arc::new(Semaphore::new(8));
    let mut id = 0;
    loop {
        let (stream, _) = listener.accept().await?;
        if let Ok(permit) = capacity.clone().try_acquire_owned() {
            id += 1;
            let events = events.clone();
            tokio::spawn(async move {
                let _permit = permit;
                client(stream, id, events).await;
            });
        }
    }
}

type Socket = WebSocketStream<TcpStream>;

async fn client(stream: TcpStream, id: u64, events: mpsc::Sender<Event>) {
    let _ = stream.set_nodelay(true);
    let handshake = |request: &Request, response: Response| {
        let status = if request.headers().contains_key("origin") {
            StatusCode::FORBIDDEN
        } else if request.uri().path() != "/v1" {
            StatusCode::NOT_FOUND
        } else {
            return Ok(response);
        };
        let mut rejection = ErrorResponse::new(None);
        *rejection.status_mut() = status;
        Err(rejection)
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(4096))
        .max_frame_size(Some(4096));
    let Ok(Ok(mut socket)) = timeout(
        TIMEOUT,
        accept_hdr_async_with_config(stream, handshake, Some(config)),
    )
    .await
    else {
        return;
    };
    let name = match timeout(TIMEOUT, next_request(&mut socket)).await {
        Ok(Some(Ok(value))) if value["type"] == "hello" => value["name"]
            .as_str()
            .map(str::trim)
            .filter(|name| {
                !name.is_empty() && name.len() <= 80 && !name.chars().any(char::is_control)
            })
            .map(str::to_owned),
        _ => None,
    };
    let Some(name) = name else {
        respond(&mut socket, json!({"type":"error", "code":"invalid_hello"})).await;
        return;
    };
    if events.send(Event::Connected(id, name)).await.is_err() {
        return;
    }
    if respond(&mut socket, json!({"type":"ready", "version":1})).await {
        commands(&mut socket, id, &events).await;
    }
    let _ = events.send(Event::Disconnected(id)).await;
}

async fn commands(socket: &mut Socket, client: u64, events: &mpsc::Sender<Event>) {
    while let Some(request) = next_request(socket).await {
        let id = request.as_ref().ok().and_then(|value| value["id"].as_u64());
        if let (Some(id), Ok(value)) = (id, &request)
            && value["type"] == "link"
        {
            let (reply, generation) = oneshot::channel();
            if events.send(Event::Link(reply)).await.is_err() {
                break;
            }
            let response = match generation.await {
                Ok(generation) => json!({"type":"link", "id":id, "generation":generation}),
                Err(_) => json!({"type":"error", "id":id, "code":"bridge_closed"}),
            };
            if !respond(socket, response).await {
                break;
            }
            continue;
        }
        let command = match (id, request) {
            (Some(_), Ok(value)) => parse_command(&value),
            (_, Err(code)) => Err(code),
            _ => Err("invalid_id"),
        };
        let result = match command {
            Ok(command) => {
                let (reply, result) = oneshot::channel();
                if events
                    .send(Event::Command {
                        client,
                        command,
                        reply,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
                result.await.unwrap_or(Err("bridge_closed"))
            }
            Err(code) => {
                if events
                    .send(Event::Rejected { client, id, code })
                    .await
                    .is_err()
                {
                    break;
                }
                Err(code)
            }
        };
        let response = match result {
            Ok(()) => json!({"type":"result", "id":id, "status":"sent"}),
            Err(code) => json!({"type":"error", "id":id, "code":code}),
        };
        if !respond(socket, response).await {
            break;
        }
    }
}

async fn next_request(socket: &mut Socket) -> Option<Result<Value, &'static str>> {
    while let Some(Ok(message)) = socket.next().await {
        match message {
            Message::Text(text) => {
                return Some(serde_json::from_str(&text).map_err(|_| "invalid_json"));
            }
            Message::Binary(_) => return Some(Err("text_required")),
            Message::Close(_) => {
                let _ = timeout(TIMEOUT, socket.flush()).await;
                return None;
            }
            Message::Ping(_) => {
                if !matches!(timeout(TIMEOUT, socket.flush()).await, Ok(Ok(()))) {
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

async fn respond(socket: &mut Socket, value: Value) -> bool {
    matches!(
        timeout(
            TIMEOUT,
            socket.send(Message::Text(value.to_string().into()))
        )
        .await,
        Ok(Ok(()))
    )
}

fn parse_command(value: &Value) -> Result<String, &'static str> {
    if value["type"] == "speed_master" {
        let master = value["master"]
            .as_u64()
            .filter(|master| (1..=4).contains(master))
            .ok_or("invalid_speed_master")?;
        let bpm = value["bpm"]
            .as_f64()
            .filter(|bpm| (0.1..=225.0).contains(bpm))
            .ok_or("invalid_bpm")?;
        return Ok(format!("SpecialMaster 3.{master} At {bpm:.2}"));
    }
    let number = |field: &str| {
        value[field]
            .as_u64()
            .and_then(|number| u16::try_from(number).ok())
            .filter(|&number| number > 0)
    };
    let page = number("page").ok_or("invalid_page")?;
    let executor = number("executor").ok_or("invalid_executor")?;
    match value["type"].as_str() {
        Some("on") => Ok(format!("On Executor {page}.{executor}")),
        Some("off") => Ok(format!("Off Executor {page}.{executor}")),
        Some("goto_cue") => {
            let cue = value["cue"]
                .as_f64()
                .filter(|cue| (0.0..=65_535.0).contains(cue))
                .filter(|cue| (cue * 1000.0 - (cue * 1000.0).round()).abs() < 1e-7)
                .ok_or("invalid_cue")?;
            let cue = format!("{cue:.3}");
            let cue = cue.trim_end_matches('0').trim_end_matches('.');
            Ok(format!("Goto Cue {cue} Executor {page}.{executor}"))
        }
        Some("fader") => {
            let level = value["level"]
                .as_f64()
                .filter(|level| (0.0..=100.0).contains(level))
                .ok_or("invalid_level")?;
            Ok(format!("Executor {page}.{executor} At {level:.2}"))
        }
        _ => Err("unknown_command"),
    }
}
