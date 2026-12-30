// The question box of the home page. It answers nothing itself: the text goes
// to the page Try it, in sessionStorage and never in the address, which would
// end up in the history and in logs.
import { addressIn } from "./try/address.js";

const form = document.getElementById("ask"), text = document.getElementById("question");
const send = document.getElementById("ask-send"), wrong = document.getElementById("ask-wrong");

const tell = (words) => { wrong.textContent = words; wrong.hidden = !words; };
const ready = () => { send.disabled = !text.value.trim(); };

text.oninput = () => { tell(""); ready(); };
text.onkeydown = (e) => {
  if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
  e.preventDefault();
  form.requestSubmit();
};
form.querySelector(".ask-box").onclick = (e) => { if (!e.target.closest("button")) text.focus(); };
for (const idea of form.querySelectorAll(".ask-ideas button")) idea.onclick = () => {
  text.value = idea.dataset.fill ?? idea.textContent;
  tell("");
  ready();
  text.focus();
};

form.onsubmit = (e) => {
  e.preventDefault();
  const question = text.value.trim();
  if (!question) return;
  if (addressIn(question)?.secret) {
    // Not handed on and not kept: it leaves the field too.
    text.value = "";
    ready();
    tell("This has the form of a private key, or of the number of a transaction. It was not sent anywhere and is not kept. Never paste a private key into a website; whoever has it has the money. If it was a key, treat that wallet as exposed. For a token or a wallet, use its address: 0x and 40 characters.");
    text.focus();
    return;
  }
  try {
    sessionStorage.setItem("langrad-ask", question);
  } catch {
    tell("This browser does not let the page hand your question on. Open Try it in the menu and ask there.");
    return;
  }
  location.href = "try/";
};
// Coming back to this page, the field still holds the text and the button must match it.
addEventListener("pageshow", ready);
ready();
