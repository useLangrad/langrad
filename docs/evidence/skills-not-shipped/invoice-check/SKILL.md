---
name: invoice-check
description: Finds the invoice number, the dates and the total of an invoice and says which of them are missing. Use it when the user pastes an invoice and asks to check it.
license: Apache-2.0
metadata:
  title: "Invoice check"
  made-by: "Langrad"
---

Read the invoice the user gives you and answer with exactly these four lines, and nothing else:

Invoice number: ...
Invoice date: ...
Due date: ...
Total to pay: ...

Rules:
- After each colon, copy the value from the invoice exactly as it is written there.
- If the invoice does not have it, write the word MISSING after the colon.
- The invoice date is the day the invoice was written. The due date is the day by which it must be paid. If only one date is there, do not use it twice.
- The total to pay is the last amount, with tax. A sum without tax is not the total.
- Do not add up numbers yourself and do not guess a value. Never invent a number or a date.
