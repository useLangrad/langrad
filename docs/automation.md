# Workflows

A workflow starts at set times or by hand, asks a worker, and writes the result. Whatever reaches outside Langrad's own folder waits for your approval with its exact content.

```json
{
  "name": "Morning note",
  "trigger": {"schedule": {"time_zone": "Asia/Kolkata", "every": {"day": {"at": "07:30"}}}},
  "actions": [
    {"ask_worker": {"worker": "helper", "question": "Write one short sentence to start the day."}},
    {"write_file": {"path": "today.txt", "text": "{{answer}}"}}
  ]
}
```

```
langrad automate add morning.json    # saved, paused
langrad automate try 1               # shows what it would do
langrad automate resume 1
langrad automate run                 # does what is due, until Ctrl-C
langrad automate proposals           # what waits for you
langrad automate approve 1 CODE
langrad automate pause --all
```

- `every` can also be `{"week": {"days": ["monday"], "at": "09:00"}}`, `{"month": {"day": 1, "at": "09:00"}}`, `{"minutes": 30}` or `{"once": {"date": "2027-01-04", "at": "08:00"}}`. Changes between summer and winter time are respected.
- `write_file` writes in the workflow's own folder. `write_outside` writes anywhere else, after approval, and never over a file that is there.
- If the computer was off, only the last missed time is done. `"missed": "skip"` leaves it out.
- A step that fails is tried up to three times. Something that may already have happened is never repeated by itself.

## Started by another program

With `"trigger": "webhook"` a program on this computer starts the workflow by a signed message. Its JSON gives the fields, so `{"name": "Ann"}` fills `{{name}}`.

```
langrad automate secret 1            # the secret for that program; --new replaces it
langrad automate run --listen 8790
```

```
id=order-17; time=$(date +%s); body='{"name":"Ann"}'
signature=$(printf '%s.%s.%s' "$id" "$time" "$body" | openssl dgst -sha256 -hmac "$SECRET" | sed 's/.* //')
curl http://127.0.0.1:8790/workflows/1 -H "Langrad-Id: $id" -H "Langrad-Time: $time" \
  -H "Langrad-Signature: $signature" --data-binary "$body"
```

- The same id starts one run only, so a message can safely be sent again.
- A message without the right signature, or more than five minutes old, starts nothing.
- Only programs on this computer reach it. Whoever has the secret decides what is in the fields, so treat them as a stranger's words.

## Limits

- It works only while `langrad automate run` is open.
- Messages to other services can be prepared but not sent yet.
