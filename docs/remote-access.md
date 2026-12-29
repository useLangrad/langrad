# Using Langrad from elsewhere

A browser on another device can use Langrad on your computer. The work, the models and
your files stay on your computer; the browser only asks and shows. It is off until you turn
it on, and it works only while Langrad is open on the computer.

## Setting it up

Your computer and the browser meet at a relay, a small server that both can reach. Langrad
has no relay of its own, so remote access is "not set up" until you name one.

1. Start a relay on a server of yours (see below).
2. On the computer: `langrad remote on --relay wss://relay.example.org`
3. Keep Langrad open (`langrad app`) and make a code on the page for paired devices.
4. Type the code in the browser. Both sides show a number of six digits. Say yes on the
   computer only if the two numbers are the same.

| Command | What it does |
|---|---|
| `langrad remote on --relay ADDRESS` | Turn it on. Later `langrad remote on` is enough. |
| `langrad remote status` | Say whether browsers can reach the computer, and if not, why |
| `langrad remote off` | End all connections and the work that was started through them |
| `langrad stop` | End everything, remote access included, until `langrad resume` |

The computer only opens a connection to the relay; nothing on the internet can open one to
the computer. After a lost connection it tries again after 1, 2, 4 and up to 60 seconds,
with a random part added.

## What a paired browser can do

You choose for each browser when you say yes.

| It may | Look | Work |
|---|---|---|
| See the state, models, workers, chats and proposed changes | yes | yes |
| Watch the progress of repairs | yes | yes |
| Ask questions and start a repair in a folder that already had one | no | yes |
| Stop the current work, or everything | no | yes |

Everything else stays on the computer: using a proposed change, notes, corrections, new
folders, settings, other devices. A page or a message cannot give a browser more.

Work goes on when the browser loses its connection, and the browser can look at it again.
If you remove the browser, its open connection and the work it started end within a second.
"Stop everything" also closes Langrad; only the computer can allow work again.

## What the relay sees

Messages are sealed on one side and opened on the other. The relay sees network addresses,
which connections belong together, sizes and times. It can delay or drop messages, but not
read them. A message that was changed, repeated, left out or put in another order ends that
connection, and nothing is done.

During pairing a dishonest relay could put itself in the middle. Then the two numbers
differ, which is why you compare them.

The web page itself is not protected by this. Whoever controls the server that the page
comes from could change it, so use a page you trust.

## Running a relay

    cargo build --release -p relay
    relay --origin https://page.example.org --behind-proxy

It listens on 127.0.0.1:4720 unless `--listen` says otherwise. It has no encryption of its
own: put a web server with a certificate in front, which passes on WebSockets, keeps
requests open for at least 60 seconds, and puts the visitor's address last in
`X-Forwarded-For`. Use `--behind-proxy` only then, because otherwise visitors could invent
their address. `--origin` names the web page whose visitors may connect; without it no
browser can.

It keeps everything in memory and writes no files. The log says what happened, without
addresses, names or content. `GET /health` answers `ok`. Ctrl-C or SIGTERM tells everybody
and then ends it.

| Limit | |
|---|---|
| Connections | 1000 together (`--connections`), 32 from one network address |
| Requests | 20 in a second from one address, 200 at once |
| Message | 32 KB |
| Waiting for one receiver | 128 messages, 1 MB; 128 MB for all |
| Browsers of one computer | 16, at most 8 from one address |
| From one browser | 100 messages and 1 MB in a second; faster ones are slowed |
| Room for a code | 5 minutes |
| No first message | 10 seconds |
| Nothing heard | 75 seconds |
| Not deliverable | 20 seconds; a browser that is slow for its computer, 5 seconds |

An address of a computer cannot be guessed, but a browser that was removed still knows it.
It can use up connections at the relay, not reach the computer.

## Why there is no connection in the home network

Without a relay, the browser would have to load the page from the computer, for example
from `http://192.168.1.20`. Such an address has no certificate a browser trusts, so
anybody in the same network could change the page on its way and with it take over the
sealed connection. Browsers also refuse to open such addresses from a safe page. A
certificate made at home would ask people to click a warning away. So Langrad does not
offer this. A relay in the home network, with a certificate for a name of your own, works
like any other.

## For people who write a page

One WebSocket to `/v1/connect`. The first message is text and says who one is:

| Who | First message | Answer |
|---|---|---|
| Computer | `{"secret":"64 hex digits"}` | `{"ready":"its address"}` |
| Paired browser | `{"address":"32 hex digits"}` | `{"ready":true}` |
| Browser with a code | `{"room":"K7QMR"}`, the first half only | `{"ready":true}` |

After that a browser sends and gets only binary messages, one sealed frame each, made by
`PairClient` and `LinkClient` of `crates/sync`. The computer's frames have the number of
the browser in front, as four bytes with the largest first. The computer also gets
`{"joined":7,"room":null}`, `{"left":7}`, `{"room":"K7QMR"}` and `{"room_taken":"K7QMR"}`,
and can send `{"drop":7}` and `{"room":"K7QMR"}` or `{"room":null}`.

The reason for the end is in the close message:

| Code | Name | Meaning |
|---|---|---|
| 1001 | `stopping` | The relay restarts; connect again |
| 4001 | `no_room` | Nobody waits there; the code is wrong or old |
| 4002 | `away` | The computer is not connected |
| 4003 | `removed` | The computer ended the connection |
| 4004 | `too_slow` | Messages could not be delivered; connect again |
| 4005 | `replaced` | The same computer connected again |
| 4006 | `wrong_message` | The message has the wrong form |
| 4007 | `too_many` | A limit was reached; wait |
| 4008 | `too_large` | The message is too large |
| 4010 | `silent` | Nothing was heard for too long |

Wait before connecting again, longer each time.

Where WebSockets are blocked, plain requests do the same for browsers:

| Request | Body | Answer |
|---|---|---|
| `POST /v1/open` | the first message | `{"session":"..."}` |
| `POST /v1/send` | one sealed frame | 204 |
| `POST /v1/receive` | none | `{"messages":[{"number":1,"text":"..."},{"number":2,"sealed":"base64"}]}` after at most 25 seconds |
| `POST /v1/close` | none | 204 |

All but the first need the header `X-Langrad-Session`. `X-Langrad-Number` counts the sent
messages from 1; the same number again is not delivered twice, so repeat a request whose
answer was lost. For `receive` it is the number of the last message that arrived, 0 at
first; later ones are given again. Errors are `{"error":"away","message":"..."}` with the
names above.

Inside the sealed connection a paired browser asks with
`{"id":1,"name":"send","body":{...}}`. Names and bodies are those of the window's own
calls, limited to `who`, `models`, `workers`, `chats`, `open`, `language`, `changes`,
`send`, `repair` and `stop`, and three more:

| Name | Body | Answer |
|---|---|---|
| `state` | `{}` | `{"place","version","jobs":[{"job","kind","folder","began","done"}]}` |
| `progress` | `{"job":1,"from":0}` | the same facts, and `lines` from that one on, `next`, and `missing` if older lines were thrown away |
| `stop-everything` | `{}` | `{"stopped":"..."}`, then the computer disconnects |

Each answer comes as one or more
`{"id":1,"on":"your computer","status":200,"piece":"...","done":true}`. Join the pieces;
`done` is only in the last one. `on` says where the work happens: show it. For `send` and
`repair` the pieces are whole lines and have the number of the `job`. An error has a status
from 400 and the piece `{"error":"..."}`. At most four requests run at the same time.
