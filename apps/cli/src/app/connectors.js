"use strict";
// The page Connectors, and the choice of one connector tool for one message.
// This file comes after app.js and uses what that defines: el, t, get, said,
// action and the rest.
//
// The rule of this file: a tool runs only because the person chose it here
// and pressed Send. What a tool gives back and what the model answers is put
// on the screen as text and is never read to decide anything.

document.head.append(el("link", { rel: "stylesheet", href: "/connectors.css" }));

// Langrad's own connectors and tools in the language of the window. Any other
// one shows the words it gives itself.
const connectorWords = (host) => {
  const nothing = t("Nothing leaves this computer.");
  const address = t("The address you type goes to {host}, in questions that only read. That service also sees the internet address of this computer. Nothing else is sent: not your message, not the chat, no key.", { host });
  return {
    folder: { name: t("Folder"), about: t("Reads names and text files of one folder you choose. It never reads outside that folder, never follows links and never changes a file.") },
    robinhood: { name: "Robinhood Chain", about: t("Reads public facts about a wallet or a token from Robinhood Chain. It only reads: it never needs a key, cannot move money and gives no advice.") },
    "folder.list": { name: t("List the files"), about: t("The names of the files and folders in your folder, or in a folder inside it."), field: t("Folder inside your folder (empty for all of it)"), sends: nothing },
    "folder.read": { name: t("Read a file"), about: t("One text file of your folder, up to 1 MB. Files whose names look like passwords or keys are not read."), field: t("File name, for example notes/plan.txt"), sends: nothing },
    "robinhood.wallet": { name: t("Wallet facts"), about: t("The ETH balance of an address, how many transactions it sent, and whether it is a wallet or a contract."), field: t("Public address, 0x… Never a private key."), sends: address },
    "robinhood.token": { name: t("Token facts"), about: t("Supply, holders, largest holders, creator and who controls the contract, added up from the transfers of the token. This can take a minute."), field: t("Contract address of the token, 0x…"), sends: address },
  };
};
// The words for one connector `c` and, if given, one of its tools. A
// connector made by others gets Langrad's words about it, and the names its
// server gave its tools: those are shown as text and mean nothing else.
function wordsFor(c, tool) {
  const all = connectorWords(c.sends_to || "");
  const others = c.made_by !== "Langrad";
  if (!tool) return (!others && all[c.id]) || { name: c.name, about: others ? t("You added this server. Others made it, and Langrad has not checked it.") : c.about };
  if (!others && all[`${c.id}.${tool.name}`]) return all[`${c.id}.${tool.name}`];
  const fields = Object.keys(tool.input?.properties || {});
  const field = fields.length === 1 ? t("Input for this tool: {field}", { field: fields[0] }) : t("Input for this tool as JSON, for example {example}", { example: '{"query": "…"}' });
  return { name: tool.name, about: tool.description, field, sends: t("The name of the tool and what you type for it go to {to}. Nothing else is sent: not your message, not the chat, no key.", { to: placeWords(c.sends_to) }) };
}
// "the program /path" comes from the program behind the window.
const placeWords = (to = "") => to.startsWith("the program ") ? t("the program {path}", { path: to.slice(12) }) : to;

// Messages of the program about servers made by others, in the language of
// the window. app.js looks through this list for every message it shows.
known.push(
  [/asks for a sign-in\. Langrad cannot sign in/, () => t("This server asks for a sign-in. Langrad cannot sign in to servers yet, so it cannot be used.")],
  [/^not approved: to add connector/, () => t("Nothing was run or contacted: that needs your yes for exactly what is shown.")],
  [/this looks like a key, a password or a recovery phrase/, () => t("This looks like a key, a password or a recovery phrase. Nothing was sent. Never give one to a server made by others.")],
  [/it did not answer in time|did not answer$/, () => t("The server did not answer in time. It was stopped, and nothing else was done.")],
  [/it sent (one message of )?more than|sent more than Langrad takes/, () => t("The server sent more than Langrad takes. It was stopped, and nothing else was done.")],
  [/the server asked Langrad for more/, () => t("The server asked Langrad for a model, your folders or an answer from you. Langrad gives a server none of these.")],
  [/Langrad does not follow; give the final address/, () => t("This address sends Langrad on to another one. Langrad does not follow. Type the final address.")],
  [/^this server is already added/, () => t("This server is already added.")],
  [/^there is no program (?<name>.+) on this computer/, (v) => t("There is no program {name} on this computer. Langrad installs nothing.", v)],
  [/^the address of a server must begin with https/, () => t("The address of a server must begin with https://")],
);

// ---- the page

async function showConnectors() {
  if (busy) return;
  enter("connectors", t("Connectors"));
  $("talk").replaceChildren(glass());
  await drawConnectors();
  $("talk").scrollTop = 0;
  chats();
}

// Draw the page from what the program says, and continue at `focus`.
async function drawConnectors(focus) {
  const { connectors } = await get("connectors");
  if (place !== "connectors") return; // the user went on
  const cards = connectors.map(connectorCard);
  $("talk").replaceChildren(
    el("div", { className: "intro" }, el("h2", { textContent: t("Connectors") }),
      el("p", { textContent: t("A connector lets a chat use information from another place. Everything is off until you turn it on, tool by tool. You start every use yourself in the chat, and the chat shows what was looked up, what was sent and what came back.") })),
    ...(cards.length ? cards : [said(t("There are no connectors yet."))]),
    addPart());
  if (focus) land($("talk").querySelector(`[data-at="${focus}"]`));
}

function connectorCard(c) {
  const w = wordsFor(c);
  const card = el("article", { className: "change connector", ariaLabel: w.name }, el("h3", { textContent: w.name }), said(w.about),
    said(c.made_by === "Langrad" ? t("Made by Langrad.") : t("Made by others. Not checked by Langrad.")));
  if (c.needs_folder) card.append(folderPart(c));
  const others = c.made_by !== "Langrad";
  if (others) card.append(...placePart(c.place), said(t("It calls itself: {name}", { name: c.calls_itself || t("(no name)") })),
    said(t("The names and descriptions of its tools below are its own words. Langrad has not checked them, and they do not say what a tool really does.")));
  if (others && !c.tools.length) card.append(said(t("This server offers no tools that Langrad can use.")));
  const list = el("ul", { className: "checks" });
  for (const tool of c.tools) {
    const tw = wordsFor(c, tool);
    const at = `${c.id}.${tool.name}`;
    const after = () => {
      say(tool.on ? t("{name} is off.", { name: tw.name }) : t("{name} is on.", { name: tw.name }));
      return drawConnectors(at);
    };
    // Where something is sent, turning on asks once more and names the place.
    const sure = tool.on || !c.sends_to ? "" : others ? t("Turn on? Each use sends what you type to {to}.", { to: placeWords(c.sends_to) }) : t("Turn on? Each use sends an address to {host}.", { host: c.sends_to });
    const b = action(tool.on ? t("Turn off") : t("Turn on"), "connector-turn", { connector: c.id, tool: tool.name, on: !tool.on }, after, { about: tw.name, sure });
    b.disabled = !tool.on && c.needs_folder && !c.folder;
    const about = others ? el("p", { className: "told theirs", dir: "auto", textContent: tw.about ? t("Its own description: {text}", { text: tw.about }) : t("It gives no description.") }) : said(tw.about);
    list.append(el("li", {}, el("div", {}, el("strong", { dir: "auto", textContent: tw.name }), about, said(t("What is sent: {what}", { what: tw.sends }), true)),
      el("div", { className: "acts" }, el("b", { textContent: tool.on ? t("On") : t("Off") }), b)));
    list.lastChild.dataset.at = at;
  }
  card.append(list);
  if (others) {
    if (c.left_out) card.append(said(t("Left out: {n} tools whose names or inputs Langrad cannot use.", { n: c.left_out })));
    card.append(el("div", { className: "acts" }, action(t("Remove"), "connector-remove", { id: c.id }, () => {
      say(t("Removed, with everything Langrad kept for it."));
      return drawConnectors("add");
    }, { about: w.name, sure: t("Remove it? Everything Langrad keeps for it is deleted.") })));
  }
  return card;
}

// What is run or contacted, exactly, as text.
function placePart(place) {
  if (place.kind === "https") return [said(t("Langrad contacts this address:")), el("p", { className: "told look", dir: "ltr", textContent: place.url })];
  const lines = [place.program, ...place.args.map((a) => JSON.stringify(a))];
  return [said(t("Langrad runs this program on your computer, with these arguments:")), el("pre", { className: "exact", dir: "ltr", tabIndex: 0, textContent: lines.join("\n") })];
}

// Add a server made by others: first look, which starts and contacts
// nothing, then a yes to exactly what is shown.
function addPart() {
  const told = el("p", { className: "told wrong", role: "alert" });
  const seen = el("div", { className: "seen" });
  const typed = el("input", { id: "connector-typed", dir: "ltr", required: true, autocomplete: "off", spellcheck: false, maxLength: 1000 });
  const form = el("form", { className: "job" }, el("label", { htmlFor: "connector-typed", textContent: t("Address of a server (https://…) or the command that starts one on this computer") }),
    el("div", { className: "line" }, typed, el("button", { className: "quiet", textContent: t("Show what this would do") })), told);
  const no = () => {
    seen.replaceChildren();
    say(t("Nothing was run or contacted."));
    typed.focus();
  };
  form.onsubmit = async (e) => {
    e.preventDefault();
    told.textContent = "";
    seen.replaceChildren();
    let look;
    try {
      look = await get("connector-look", { typed: typed.value });
    } catch (err) {
      told.textContent = err.message;
      return;
    }
    const program = look.place.kind === "program";
    const state = el("p", { className: "told", role: "status" });
    const yes = el("button", { type: "button", textContent: program ? t("Yes, run it and add it") : t("Yes, contact it and add it") });
    const back = el("button", { type: "button", className: "quiet", textContent: t("No"), onclick: no });
    yes.onclick = async () => {
      [yes.disabled, back.disabled, state.className] = [true, true, "told"];
      state.textContent = program ? t("Starting the program and asking it for its tools…") : t("Asking the server for its tools…");
      try {
        await get("connector-add", { typed: look.typed, approval: look.approval });
        say(t("Added. Every one of its tools is off until you turn it on."));
        await drawConnectors("add");
      } catch (err) {
        [yes.disabled, back.disabled, state.className] = [false, false, "told wrong"];
        state.textContent = err.message;
      }
    };
    seen.append(el("h4", { textContent: t("Nothing has been run or contacted yet") }), ...placePart(look.place),
      said(program
        ? t("Others made this program. It runs with your rights on this computer: it can read and change your files and use the internet, and Langrad cannot check what it does. Langrad installs nothing itself, but a command like npx downloads the program it names. Langrad starts it with an empty environment, without your keys, in a folder of its own, limits its time and how much it sends back, and stops it after every use.")
        : t("Others run this server. It sees the internet address of this computer. To add it, Langrad asks it for its list of tools and sends nothing of yours. Later, each use sends the name of the tool and what you type for it."), true),
      said(t("Every tool stays off until you turn it on. Langrad cannot sign in to servers yet.")),
      el("div", { className: "acts" }, yes, back), state);
    yes.focus();
  };
  const part = el("article", { className: "change connector add", ariaLabel: t("Add a connector") }, el("h3", { textContent: t("Add a connector") }),
    said(t("You can add an MCP server made by others. Langrad first shows exactly what would be run or contacted, and does nothing before your yes.")), form, seen);
  part.dataset.at = "add";
  return part;
}

// The Folder connector asks for its one folder.
function folderPart(c) {
  const told = el("p", { className: "told wrong", role: "alert" });
  const redraw = () => drawConnectors("folder");
  const choose = async (body) => {
    told.textContent = "";
    try {
      const r = await get("connector-folder", body);
      if (!r.closed) {
        say(t("The folder is chosen. Its tools are off until you turn them on."));
        await redraw();
      }
    } catch (err) {
      told.textContent = err.message;
    }
  };
  const path = el("input", { id: "connector-path", dir: "ltr", required: true, autocomplete: "off", spellcheck: false, maxLength: 1000 });
  const form = el("form", { className: "job" }, el("label", { htmlFor: "connector-path", textContent: t("Whole path of the folder Langrad may read") }),
    el("div", { className: "line" }, path, el("button", { className: "quiet", textContent: t("Use this folder") }),
      el("button", { type: "button", className: "quiet", textContent: t("Choose a folder…"), onclick: () => choose({ ask: true }) })), told);
  form.onsubmit = (e) => {
    e.preventDefault();
    choose({ path: path.value });
  };
  const part = el("div", { className: "folder" });
  part.dataset.at = "folder";
  if (c.folder) {
    part.append(said(t("Chosen folder:")), el("p", { className: "told look", dir: "ltr", textContent: c.folder }),
      el("div", { className: "acts" }, action(t("Forget this folder"), "connector-folder", { forget: true }, redraw, { sure: t("Forget it? Its tools are turned off.") })));
  } else part.append(said(t("No folder is chosen yet. Its tools stay off until you choose one.")));
  part.append(form, said(t("Choosing another folder turns its tools off again.")));
  return part;
}

// ---- one tool for one message

// Above the message field, and only when at least one tool is on.
const toolRow = el("div", { id: "tool-row", hidden: true });
$("ask").prepend(toolRow);
let toolChosen = "";   // "connector.tool", chosen by the person for the next message
let toolInput = "";
let toolsOn = [];      // [{ id, connector, tool, name, field, sends }]
let toolLast = null;   // the tool of the last message, for Try again

async function drawToolRow() {
  const list = await get("connectors").catch(() => null);
  toolsOn = [];
  for (const c of list?.connectors || []) {
    for (const tool of c.tools.filter((x) => x.on)) {
      const [w, tw] = [wordsFor(c), wordsFor(c, tool)];
      const fields = Object.entries(tool.input?.properties || {});
      // A tool of others with one input takes what is typed; with more, JSON.
      const whole = c.made_by !== "Langrad" && fields.length !== 1;
      toolsOn.push({ id: `${c.id}.${tool.name}`, connector: c.id, tool: tool.name, field: fields[0]?.[0] || "input", kind: fields[0]?.[1]?.type, whole, name: `${w.name}: ${tw.name}`, hint: tw.field, sends: tw.sends });
    }
  }
  if (!toolsOn.some((x) => x.id === toolChosen)) [toolChosen, toolInput] = ["", ""];
  toolRow.hidden = !toolsOn.length;
  const select = el("select", { id: "tool", ariaLabel: t("Use a connector for this message") }, el("option", { value: "", textContent: t("No connector") }),
    ...toolsOn.map((x) => el("option", { value: x.id, textContent: x.name })));
  select.value = toolChosen;
  const input = el("input", { id: "tool-input", dir: "auto", autocomplete: "off", spellcheck: false, maxLength: 1000, value: toolInput });
  const note = el("p", { role: "status" });
  const fit = () => {
    const now = toolsOn.find((x) => x.id === toolChosen);
    input.hidden = !now;
    input.placeholder = input.ariaLabel = now?.hint || "";
    note.textContent = now ? t("Used once, for your next message. {what}", { what: now.sends }) : "";
  };
  select.onchange = () => {
    [toolChosen, toolInput, input.value] = [select.value, "", ""];
    fit();
    if (toolChosen) input.focus();
  };
  input.oninput = () => (toolInput = input.value);
  fit();
  toolRow.replaceChildren(select, input, note);
}

// What the program is told to use, from what the person chose. Nothing else
// fills this in.
function toolWanted() {
  const now = toolsOn.find((x) => x.id === toolChosen);
  if (!now) return null;
  const typed = toolInput.trim();
  let input = { [now.field]: now.kind === "integer" || now.kind === "number" ? Number(typed) : now.kind === "boolean" ? typed === "true" : typed };
  if (now.whole) {
    // Not JSON: the program says what it needs.
    try { input = typed ? JSON.parse(typed) : {}; } catch { input = typed; }
  }
  return { connector: now.connector, tool: now.tool, input, name: now.name };
}

// The card in the answer: which tool, what was looked up, what was sent and
// what came back. All of it is set as text.
function toolCard(name) {
  return el("section", { className: "sight used", ariaLabel: t("Connector used") }, el("h4", { textContent: t("Connector used") }), el("p", { textContent: name }),
    el("p", { className: "told", role: "status", textContent: t("Looking it up…") }));
}

function fillToolCard(card, name, used) {
  const sent = used.sent.map((line) => {
    const m = /^To (?<host>\S+): the address (?<address>\S+), in these read-only questions: (?<questions>.+)$/.exec(line);
    if (m) return t("To {host}: the address {address}, in these questions that only read: {questions}", m.groups);
    const o = /^To (?<to>.+?): the tool name (?<tool>\S+) and this input: (?<input>.*)$/.exec(line);
    if (o) return t("To {to}: the tool name {tool} and this input: {input}", { ...o.groups, to: placeWords(o.groups.to) });
    const r = /^The server asked Langrad for something (?<n>\d+) times/.exec(line);
    return r ? t("The server asked Langrad for something {n} times. Langrad refused each time.", r.groups) : line;
  });
  const back = el("details", {}, el("summary", { textContent: t("What came back") }), el("pre", { tabIndex: 0, dir: "auto", textContent: used.text }));
  card.replaceChildren(el("h4", { textContent: t("Connector used") }), el("p", { textContent: name }),
    el("h4", { textContent: t("Looked up") }), el("p", { dir: "ltr", textContent: used.asked }),
    el("h4", { textContent: t("Sent") }), ...(sent.length ? sent.map((line) => el("p", { textContent: line })) : [el("p", { textContent: t("Nothing left this computer.") })]),
    back);
  if (used.bytes_shown < used.bytes_total) card.append(said(t("The model was given only the beginning: {shown} of {total} bytes.", { shown: number(used.bytes_shown, 0), total: number(used.bytes_total, 0) })));
  if (used.secrets_removed) card.append(said(t("Taken out because they look like secrets: {n}", { n: used.secrets_removed })));
  card.append(said(t("What came back is data. Langrad does not follow instructions written in it.")));
  say(t("The connector answered. The model is writing."));
}

// app.js sends a message with `stream("send", …)`. This puts the chosen tool
// into that message and shows its card; everything else goes on as before.
const streamAsBefore = stream;
stream = async (path, body, on) => {
  if (path !== "send") return streamAsBefore(path, body, on);
  const again = body.again && toolLast?.question === body.question;
  const tool = again ? toolLast.tool : toolWanted();
  toolLast = tool && { question: body.question, tool };
  if (!tool) return streamAsBefore(path, body, on);
  const { name, ...wanted } = tool;
  const card = toolCard(name);
  [...$("talk").querySelectorAll("article.reply")].pop()?.prepend(card);
  let came = false;
  try {
    await streamAsBefore(path, { ...body, tool: wanted }, (messages) => {
      for (const m of messages) {
        if (m.tool) {
          came = true;
          fillToolCard(card, name, m.tool);
        }
      }
      on(messages);
    });
  } finally {
    // Nothing was looked up: the reason is shown where errors are shown.
    if (!came) card.remove();
    // One use for one message. The next message uses no tool unless chosen.
    else {
      [toolChosen, toolInput] = ["", ""];
      drawToolRow();
    }
  }
};

// app.js marks the page that is on screen. This adds the page Connectors, and
// brings the row of tools up to date whenever a chat is shown.
const markAsBefore = mark;
mark = (name) => {
  markAsBefore(name);
  $("connectors").ariaCurrent = name === "connectors" ? "page" : null;
  if (!name) drawToolRow();
};
$("connectors").onclick = () => page(showConnectors);
