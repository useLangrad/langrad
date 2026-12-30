// The Worker of src/index.js with pretended places and pretended secrets.
import { worker } from "../../src/index.js";

export { Chat, Shared } from "../../src/index.js";
export default worker({ api: "http://127.0.0.1:8799/telegram/bot", node: "http://127.0.0.1:8799/chain", token: "PRETENDED", secret: "pretended-secret" });
