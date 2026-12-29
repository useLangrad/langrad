const $ = (id) => document.getElementById(id);
const turns = [];
let stop; // ends the answer that is being written

const down = () => { $("scroll").scrollTop = $("scroll").scrollHeight; };
const line = (look, text) => {
  const p = document.createElement("p");
  p.className = look;
  p.textContent = text;
  $("talk").append(p);
  down();
  return p;
};

const working = (on) => {
  $("go").textContent = on ? "Stop" : "Send";
  $("state").textContent = on ? "Answering" : "Ready";
};

async function ask(question) {
  stop = new AbortController();
  working(true);
  line("you", question);
  const p = line("it", "");
  try {
    const reply = await fetch("/api/ask", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ question, turns: turns.slice(-6) }),
      signal: stop.signal,
    });
    if (!reply.ok) throw new Error((await reply.text()).slice(0, 300));
    for (const reader = reply.body.pipeThrough(new TextDecoderStream()).getReader(); ;) {
      const { done, value } = await reader.read();
      if (done) break;
      p.textContent += value;
      down();
    }
    if (!p.textContent) throw new Error("No answer came. Try again.");
  } catch (e) {
    if (e.name !== "AbortError") line("wrong", e instanceof TypeError ? "No connection to the server. Try again." : e.message);
  }
  if (p.textContent) turns.push([question, p.textContent]);
  else p.remove();
  stop = undefined;
  working(false);
}

$("form").onsubmit = (e) => {
  e.preventDefault();
  if (stop) return stop.abort();
  const question = $("question").value.trim();
  if (!question) return;
  $("question").value = "";
  $("begin").hidden = true;
  ask(question);
};
$("question").onkeydown = (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
    e.preventDefault();
    if (!stop) $("form").requestSubmit();
  }
};
for (const idea of $("ideas").children) idea.onclick = () => {
  $("question").value = idea.textContent;
  $("form").requestSubmit();
};
$("question").focus();
