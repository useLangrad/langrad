# Connectors send nothing before a yes, 31 December 2026

What was checked: which hosts the app contacts while the page Connectors is used, step by step. Run on an Apple M4 with macOS, with `node tools/connector-traffic.mjs`, the built app (`target/debug/langrad`) and the model Qwen3 0.6B. The raw record is `2026-12-31-connectors-traffic.jsonl`: first one line per step, then one line per connection.

How it was recorded: the app ran in a fresh home inside a macOS sandbox (`/usr/bin/sandbox-exec`) that refuses every connection except to this computer. The only way out was a proxy of the script, which wrote down the host of every connection and passed it on. What the sandbox refused was read from the log of macOS afterwards. A control at the start (one connection that must be refused) was refused and was in that log.

| Step | Contacted |
|---|---|
| The app starts and its window loads | nobody |
| Open the page Connectors and look at each connector | nobody |
| Folder: choose a folder, turn a tool on, use it from a chat | nobody |
| Robinhood Chain: try to use it while it is off (refused) | nobody |
| Robinhood Chain: turn the tool on, without using it | nobody |
| Robinhood Chain: use it once from a chat | rpc.mainnet.chain.robinhood.com |
| Add a connector: type the address and look, up to just before the yes | nobody |
| Add a connector: a yes that is not for this address (refused) | nobody |
| Add a connector: yes | docs.mcp.cloudflare.com |
| Added server: try to use a tool while it is off (refused) | nobody |
| Added server: turn one tool on, without using it | nobody |
| Added server: use the tool once from a chat | docs.mcp.cloudflare.com |
| A message without a connector | nobody |
| Added server: remove it | nobody |

Three connections in all, each to the host that the page had named before the yes. The sandbox refused nothing, so nothing tried to go around the proxy.

The server made by others was the public documentation search of Cloudflare, `https://docs.mcp.cloudflare.com/mcp`: it needs no sign-in and only searches public pages. Nothing was downloaded or installed for it. The address looked up on Robinhood Chain was a public pool contract.

## Limits

- The record holds hosts and the number of bytes, not what was sent: the connections are encrypted and the proxy does not open them. What goes to a server is checked by the tests of `crates/connect`, against a server on this computer that keeps every request.
- Looking up the name of a host is done by the proxy here, not by the app, and macOS does that for every program through its own service, which this sandbox does not close. A program that only asks for a name would not be seen.
- Connections to this computer itself are allowed and not recorded: the window talks to the app that way.
- Only the steps in the table were walked, through the same requests the page makes, not by clicking in a browser. The page was used by hand in Chrome separately, without recording.
- A server that is a program on this computer was not part of this record. In this sandbox such a program could reach nobody, so the record would say nothing about what it does when Langrad runs normally: there a program made by others can use the internet by itself, and Langrad says so before the yes.
- The record is of one run, on one computer, with the public chain service and one public server. The app was started in a sandbox with a proxy set, which is not how a person starts it. In a run before this one the chain service broke off in the middle of the lookup; the hosts contacted were the same.
