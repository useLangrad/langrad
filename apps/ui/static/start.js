import start from "./ui.js";

start({ module_or_path: new URL("./ui.wasm", import.meta.url) }).catch((why) => {
  const text = document.createElement("p");
  text.className = "broken";
  text.setAttribute("role", "alert");
  text.textContent = "This browser could not start Langrad. Update the browser, then load the page again. " + why;
  document.body.replaceChildren(text);
});
