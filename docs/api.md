# Using your workers from other programs

Programs on your computer can ask your workers through an API in the style of OpenAI's, or through MCP. Nothing leaves the computer and nothing is charged.

```
langrad api key editor       # shows the key once
langrad api serve            # http://127.0.0.1:8787/v1
langrad api keys
langrad api revoke key_…
```

Set the address and the key in your program, and choose a model from `/v1/models`: `worker/NAME` is the version of your worker that is in use, `local/MODEL` an installed model without training.

```
curl http://127.0.0.1:8787/v1/chat/completions \
  -H "Authorization: Bearer $KEY" -H "Content-Type: application/json" \
  -d '{"model": "worker/rust-helper", "messages": [{"role": "user", "content": "Hello"}]}'
```

For MCP, let your program start `langrad api mcp` with the key in the variable `LANGRAD_KEY`.

## Safety

- Only programs on this computer can connect, and web pages are refused.
- A key can use models and read its own runs. It cannot approve anything, change your workers or read your chats and corrections.
- Only a digest of the key is saved. Questions are not saved; answers are kept for 24 hours, so that a program can read them again after a lost connection.

## Limits

- One answer at a time; others wait. Question and answer together have 8192 tokens.
- Tool calls, images, `stop` and several answers at once are refused with a clear message.
- It was tried with `curl`, not with OpenAI's own client programs.
