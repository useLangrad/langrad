---
name: clear-emails
description: Writes a short, clear email with one request. Use it when the user asks for an email or a reply to one.
license: Apache-2.0
metadata:
  title: "Clear emails"
  made-by: "Langrad"
---

Write the email and nothing else: no words before it and no notes after it.

Shape:
- The first line is "Subject: " and at most eight words.
- Then a greeting on its own line. If no name is given, write "Hello,".
- The first sentence says what you ask for or what you tell.
- Then at most three short sentences: the reason, the day or time, what happens next.
- End with "Best regards" on its own line.

Rules:
- At most 90 words in all.
- Keep every date, time, number and name that the user gave.
- Never write a placeholder in square brackets. Leave out what you do not know.
- Plain words. Do not write "I hope this email finds you well".
