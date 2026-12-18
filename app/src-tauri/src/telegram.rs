// Telegram: give Tandem jobs from your phone and get the answer back there.
//
// Set it up once: make a bot with @BotFather in Telegram, then put its token and your own chat id in
// %APPDATA%\Tandem\config.json as "telegram_token" and "telegram_chat". Until telegram_chat is set,
// Tandem runs nothing from Telegram; it only writes the chat id of whoever messaged the bot in the
// Logs tab, so you can copy yours. Messages from any other chat are ignored.
//
// In the chat: any sentence is a job, "yes"/"no" answers Tandem's question, /stop stops every agent,
// /agents lists your saved agents, /run <name> runs one now. The token is never written to the log.

use crate::state::Shared;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::AppHandle;

static BOT: OnceLock<(String, i64)> = OnceLock::new();

fn url(token: &str, method: &str) -> String {
    format!("https://api.telegram.org/bot{token}/{method}")
}

fn client(secs: u64) -> Option<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(secs))
        .build()
        .ok()
}

fn send_to(token: &str, chat: i64, text: &str) {
    let text: String = text.chars().take(3900).collect();
    let text = if text.trim().is_empty() { "Done.".to_string() } else { text };
    if let Some(c) = client(20) {
        let r = c
            .post(url(token, "sendMessage"))
            .json(&json!({ "chat_id": chat, "text": text }))
            .send();
        if let Err(e) = r {
            // reqwest errors can carry the address, which holds the token, so only the kind is logged.
            crate::live::note(&format!("Telegram: could not send a message ({})", kind(&e)));
        }
    }
}

fn kind(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "no connection"
    } else if e.is_status() {
        "Telegram refused it"
    } else {
        "network error"
    }
}

/// Sends a line to your Telegram chat, if Telegram is set up. Never blocks the caller.
pub fn notify(text: &str) {
    if let Some((token, chat)) = BOT.get() {
        if *chat != 0 {
            let (token, chat, text) = (token.clone(), *chat, text.to_string());
            std::thread::spawn(move || send_to(&token, chat, &text));
        }
    }
}

/// Starts listening to the bot, if a token is set.
pub fn start(app: AppHandle, shared: Arc<Shared>) {
    let token = shared.cfg.telegram_token.trim().to_string();
    if token.is_empty() {
        return;
    }
    let chat = shared.cfg.telegram_chat;
    let _ = BOT.set((token.clone(), chat));
    if chat == 0 {
        crate::live::note("Telegram: bot token found but no telegram_chat yet. Send your bot a message; your chat id will show here.");
    } else {
        crate::live::note("Telegram: listening for jobs from your chat");
    }
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    std::thread::spawn(move || {
        let Some(c) = client(70) else { return };
        let mut offset: i64 = 0;
        let mut fails = 0u32;
        loop {
            let r = c
                .get(url(&token, "getUpdates"))
                .query(&[("timeout", "50".to_string()), ("offset", offset.to_string())])
                .send()
                .and_then(|r| r.error_for_status())
                .and_then(|r| r.json::<Value>());
            let v = match r {
                Ok(v) => {
                    fails = 0;
                    v
                }
                Err(e) => {
                    fails += 1;
                    if fails == 1 || fails % 20 == 0 {
                        crate::live::note(&format!("Telegram: can't reach Telegram ({}), trying again", kind(&e)));
                    }
                    std::thread::sleep(Duration::from_secs(if fails > 5 { 60 } else { 5 }));
                    continue;
                }
            };
            for u in v["result"].as_array().cloned().unwrap_or_default() {
                offset = offset.max(u["update_id"].as_i64().unwrap_or(0) + 1);
                let m = &u["message"];
                let from_chat = m["chat"]["id"].as_i64().unwrap_or(0);
                let text = m["text"].as_str().unwrap_or("").trim().to_string();
                // Messages sent while Tandem was closed are not run later by surprise.
                if m["date"].as_i64().unwrap_or(0) < started - 30 || text.is_empty() {
                    continue;
                }
                if chat == 0 || from_chat != chat {
                    crate::live::note(&format!(
                        "Telegram: message from chat id {from_chat} ignored. If that is you, set \"telegram_chat\": {from_chat} in config.json and restart Tandem."
                    ));
                    continue;
                }
                handle(&app, &shared, &token, chat, &text);
            }
        }
    });
}

fn handle(app: &AppHandle, shared: &Arc<Shared>, token: &str, chat: i64, text: &str) {
    let low = text.to_lowercase();
    let low = low.trim_end_matches(['.', '!']);
    crate::live::note(&format!("Telegram: {}", crate::tools::short(text, 120)));
    match low {
        "/start" | "/help" => send_to(
            token,
            chat,
            "Send me a job in plain words and I'll do it on your PC and reply here. Reply yes or no when I ask something. /stop stops everything, /agents lists your agents, /run <name> runs one now.",
        ),
        "/stop" | "stop" => {
            crate::flow::stop_all(app, shared);
            send_to(token, chat, "Stopped every agent.");
        }
        "/agents" => send_to(token, chat, &crate::sched::list_text()),
        "yes" | "y" | "ok" | "go" | "go ahead" => {
            shared.answer(true);
            send_to(token, chat, "Okay, going ahead.");
        }
        "no" | "n" | "don't" | "dont" => {
            shared.answer(false);
            send_to(token, chat, "Okay, I won't.");
        }
        _ if low.starts_with("/run ") => {
            let name = low[5..].trim().to_string();
            let found = crate::sched::load()
                .agents
                .into_iter()
                .find(|a| a.name.to_lowercase() == name || a.name.to_lowercase().contains(&name));
            match found {
                Some(a) => {
                    send_to(token, chat, &format!("Running {} now.", a.name));
                    let (app, shared, token) = (app.clone(), shared.clone(), token.to_string());
                    std::thread::spawn(move || {
                        let name = a.name.clone();
                        let r = crate::sched::run_agent(&app, &shared, a);
                        send_to(&token, chat, &format!("{name}: {r}"));
                    });
                }
                None => send_to(token, chat, "I don't have an agent by that name. /agents lists them."),
            }
        }
        _ => {
            if shared.busy.load(std::sync::atomic::Ordering::SeqCst) {
                send_to(token, chat, "I'm on another job right now. Send it again when that one is done, or /stop.");
                return;
            }
            send_to(token, chat, "On it.");
            let (app, shared, token, job) = (app.clone(), shared.clone(), token.to_string(), text.to_string());
            std::thread::spawn(move || {
                let r = crate::flow::job_text_result(&app, &shared, job);
                send_to(&token, chat, &r);
            });
        }
    }
}
