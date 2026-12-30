//! The page Connectors, and the one use of a connector tool that a message in
//! the chat can ask for. The person chooses the tool and its input on the
//! page; nothing a model or a tool writes is read here to decide what runs.

use super::{CONTEXT, Lines, MOST_TOKENS, WHOLE_PATH};
use anyhow::{Context, Result, ensure};
use chain::{
    Watch,
    node::{Network, Service},
};
use connect::{Outside, Used, Wanted};
use engine::{Tokenizer, store::Store};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// Where the chain service is, without the rest of its address: a service the
/// user pays for has its key there.
fn host(url: &str) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let rest = rest.split(['/', '?', '#']).next().unwrap_or_default();
    rest.rsplit('@').next().unwrap_or_default().to_string()
}

/// The chain service the user chose, or the public one of the chain
fn service(home: &Path) -> Result<String> {
    Watch::open(home)?.service(Network::Main)
}

/// Ask with the normal macOS window. `None` if the user closed it.
fn ask_for_folder() -> Result<Option<String>> {
    ensure!(
        cfg!(target_os = "macos"),
        "type the whole path of the folder instead"
    );
    let out = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "POSIX path of (choose folder with prompt \"Choose the folder Langrad may read\")",
        ])
        .output()
        .context("type the whole path of the folder instead")?;
    let path = String::from_utf8(out.stdout)?.trim().to_string();
    Ok((out.status.success() && !path.is_empty()).then_some(path))
}

pub fn command(home: &Path, name: &str, v: &Value) -> Result<Value> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
    match name {
        "connectors" => {}
        "connector-turn" => {
            let on = v["on"].as_bool().context("on is missing")?;
            connect::turn(home, &text("connector"), &text("tool"), on)?;
        }
        "connector-folder" => {
            let path = if v["forget"] == json!(true) {
                None
            } else if v["ask"] == json!(true) {
                match ask_for_folder()? {
                    Some(path) => Some(PathBuf::from(path)),
                    // The window was closed: nothing changes.
                    None => return Ok(json!({"closed": true})),
                }
            } else {
                let path = PathBuf::from(text("path"));
                ensure!(path.is_absolute(), "{WHOLE_PATH}");
                Some(path)
            };
            connect::choose_folder(home, path.as_deref())?;
        }
        // Shows what adding would run or contact. Nothing is started or sent.
        "connector-look" => return connect::look_at(home, &text("typed")),
        // After a yes to exactly that: started or contacted for the first time.
        "connector-add" => {
            connect::add(home, &text("typed"), &text("approval"))?;
        }
        "connector-remove" => connect::remove(home, &text("id"))?,
        _ => anyhow::bail!("not found"),
    }
    connect::listing(home, &host(&service(home)?))
}

/// Whether the tool is on and its input usable. Nothing is read or sent.
pub fn ready(home: &Path, wanted: &Wanted) -> Result<()> {
    connect::ready(home, wanted).map(|_| ())
}

/// Tokens of a question with its data that leave room for the answer and for
/// the instructions every chat begins with
const ROOM: usize = CONTEXT - MOST_TOKENS - 256;

/// Use the tool once and tell the page what was looked up, what was sent and
/// what came back. The result is cut until the model can read it with the
/// question; how much of it is left is part of what the page is told.
pub fn look_up(
    home: &Path,
    wanted: &Wanted,
    model: &str,
    about: &str,
    question: &str,
    lines: &mut Lines,
) -> Result<Used> {
    // First, so that nothing is looked up or sent for a model that is not there.
    let dir = Store::new(home).path(model)?;
    let _ = lines.send(&json!({"looking": true}));
    let url = service(home)?;
    let node = Service::new(&url)?;
    let outside = Outside {
        node: &node,
        host: &host(&url),
    };
    let mut used = connect::use_tool(home, &outside, wanted)?;
    let words = Tokenizer::load(&dir.join("tokenizer.json"))?;
    let fixed = words.encode(about)?.len();
    while used.bytes_shown > 200
        && fixed + words.encode(&connect::prompt(&used, question))?.len() > ROOM
    {
        used.cut_to(used.bytes_shown / 4 * 3);
    }
    let _ = lines.send(&json!({"tool": used}));
    Ok(used)
}

#[cfg(test)]
mod tests {
    use super::super::{App, new_key, system};
    use super::*;
    use engine::Device;
    use std::{
        fs,
        io::{Read, Write},
        net::TcpStream,
        sync::{Arc, Mutex, atomic::AtomicBool},
        time::Duration,
    };
    use tiny_http::Server;

    fn ask(app: &App, key: &str, path: &str, body: &Value) -> String {
        let body = body.to_string();
        let mut s = TcpStream::connect(&app.address).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(s, "POST /api/{path} HTTP/1.1\r\nHost: {}\r\nX-Langrad-Key: {key}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", app.address, body.len()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn hosts_are_shown_without_keys() {
        assert_eq!(
            host("https://rpc.mainnet.chain.robinhood.com"),
            "rpc.mainnet.chain.robinhood.com"
        );
        assert_eq!(
            host("https://paid.example/v2/SECRET?key=SECRET"),
            "paid.example"
        );
        assert_eq!(
            host("https://user:SECRET@paid.example:8443/x"),
            "paid.example:8443"
        );
    }

    #[test]
    fn connectors_are_off_until_the_page_turns_them_on() {
        let place = std::env::temp_dir().join(format!("langrad-connectors-{}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        let (home, notes) = (place.join("home"), place.join("notes"));
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("plan.txt"), "The meeting is on Friday.").unwrap();
        let server = Server::http("127.0.0.1:0").unwrap();
        let app = Arc::new(App {
            system: Arc::new(system::System::open(&home, false).unwrap()),
            fetch: |_, _| Ok(Box::new(&b"not the model"[..])),
            home: home.clone(),
            device: Device::Cpu,
            address: server.server_addr().to_string(),
            key: new_key().unwrap(),
            loaded: Mutex::new(None),
            speaker: Mutex::new(None),
            stop: AtomicBool::new(false),
            gpu: Default::default(),
        });
        let inside = app.clone();
        std::thread::spawn(move || {
            for r in server.incoming_requests() {
                let inside = inside.clone();
                std::thread::spawn(move || inside.serve(r));
            }
        });
        let key = app.key.as_str();
        let get = |path: &str, body: Value| ask(&app, key, path, &body);
        let send = |tool: Value| {
            let body = json!({"chat": null, "temporary": true, "who": "model:none", "question": "What is in it?",
                "again": false, "turns": [], "tool": tool});
            ask(&app, key, "send", &body)
        };

        // Both are listed with every tool and what is sent, and all are off.
        let all = get("connectors", json!({}));
        for part in [
            "\"Folder\"",
            "\"Robinhood Chain\"",
            "\"list\"",
            "\"read\"",
            "\"wallet\"",
            "\"token\"",
            "Nothing leaves this computer.",
            "\"sends_to\":\"rpc.mainnet.chain.robinhood.com\"",
            "\"folder\":null",
        ] {
            assert!(all.contains(part), "{part}: {all}");
        }
        assert!(
            all.contains("\"on\":false") && !all.contains("\"on\":true"),
            "{all}"
        );
        // Only the opened page turns something on.
        let on = |connector: &str, tool: &str, on: bool| json!({"connector": connector, "tool": tool, "on": on});
        assert!(
            ask(&app, "", "connector-turn", &on("robinhood", "wallet", true)).contains(" 403 ")
        );
        assert!(ask(&app, "", "connectors", &json!({})).contains(" 403 "));
        assert!(!get("connectors", json!({})).contains("\"on\":true"));

        // A tool that is off cannot be used from the chat.
        let read =
            |file: &str| json!({"connector": "folder", "tool": "read", "input": {"file": file}});
        let wallet =
            |a: &str| json!({"connector": "robinhood", "tool": "wallet", "input": {"address": a}});
        let place_on_chain = "0x1111111111111111111111111111111111111111";
        assert!(send(read("plan.txt")).contains("turned off"));
        assert!(send(wallet(place_on_chain)).contains("turned off"));
        assert!(send(json!({"connector": "folder", "tool": "delete"})).contains("has no tool"));
        assert!(
            send(json!({"connector": "mail", "tool": "read"})).contains("there is no connector")
        );

        // The folder connector asks for its folder.
        assert!(
            get("connector-turn", on("folder", "read", true)).contains("choose the folder first")
        );
        assert!(get("connector-folder", json!({"path": "notes"})).contains("whole path"));
        assert!(
            get("connector-folder", json!({"path": home})).contains("holds the files of this app")
        );
        let chosen = get("connector-folder", json!({"path": notes}));
        assert!(
            chosen.contains("/notes\"") && !chosen.contains("\"on\":true"),
            "{chosen}"
        );
        let turned = get("connector-turn", on("folder", "read", true));
        assert_eq!(turned.matches("\"on\":true").count(), 1, "{turned}");
        assert!(
            get(
                "connector-turn",
                json!({"connector": "folder", "tool": "read"})
            )
            .contains("on is missing")
        );

        // On, and with a usable name, it goes on to the model. That is not
        // installed here, so nothing is read and nothing is in the record.
        assert!(send(read("plan.txt")).contains("not installed"));
        assert!(policy::activity(&home, 10).unwrap().is_empty());
        for bad in ["../home/language", "/etc/hosts", ".env", ""] {
            let said = send(read(bad));
            assert!(
                !said.contains("not installed") && said.contains("\"error\""),
                "{bad}: {said}"
            );
        }
        // Its neighbour is still off, and so is the other connector.
        assert!(send(json!({"connector": "folder", "tool": "list"})).contains("turned off"));
        assert!(send(wallet(place_on_chain)).contains("turned off"));

        // What could be the key of a wallet is refused and not repeated.
        assert!(get("connector-turn", on("robinhood", "wallet", true)).contains(" 200 "));
        assert!(send(wallet(place_on_chain)).contains("not installed"));
        let secret = "ab".repeat(32);
        let said = send(wallet(&secret));
        assert!(
            said.contains("private key") && !said.contains(&secret),
            "{said}"
        );
        assert!(policy::activity(&home, 10).unwrap().is_empty());

        // Turning off works, and so does taking the folder away.
        assert!(get("connector-turn", on("robinhood", "wallet", false)).contains(" 200 "));
        assert!(send(wallet(place_on_chain)).contains("turned off"));
        let gone = get("connector-folder", json!({"forget": true}));
        assert!(
            gone.contains("\"folder\":null") && !gone.contains("\"on\":true"),
            "{gone}"
        );
        assert!(send(read("plan.txt")).contains("turned off"));
        // A server made by others: looking starts and contacts nothing, and
        // without the yes for exactly that nothing is added.
        let looked = get(
            "connector-look",
            json!({"typed": "https://mcp.example.com/mcp"}),
        );
        assert!(
            looked.contains("\"host\":\"mcp.example.com\"") && looked.contains("\"approval\""),
            "{looked}"
        );
        assert!(!home.join("connectors").exists());
        let add = |code: &str| json!({"typed": "https://mcp.example.com/mcp", "approval": code});
        assert!(get("connector-add", add("")).contains("not approved"));
        assert!(ask(&app, "", "connector-add", &add("")).contains(" 403 "));
        assert!(
            get(
                "connector-look",
                json!({"typed": "http://mcp.example.com/"})
            )
            .contains("https://")
        );
        assert!(
            get("connector-look", json!({"typed": "no-such-program-here"})).contains("no program")
        );
        assert!(get("connector-remove", json!({"id": "folder"})).contains("no added server"));
        assert!(!get("connectors", json!({})).contains("\"made_by\":\"others\""));
        assert!(!home.join("connectors").exists());
        // A message without a tool is as before.
        let plain = json!({"chat": null, "temporary": true, "who": "model:none", "question": "hi", "again": false, "turns": []});
        assert!(ask(&app, key, "send", &plain).contains("not installed"));
        drop(app);
        let _ = fs::remove_dir_all(&place);
    }
}
