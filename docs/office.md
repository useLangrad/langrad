# Writing, invoices, holdings and research

Works offline. Nothing is sent, and a file is only written where you say, never over one that is there.

```
langrad office write "Tell Maria that the delivery moves to 11 January 2027" --tone friendly --out mail.txt
langrad office write "Answer this" --about their-mail.txt --name "Maria Keller"
langrad office invoice bill.pdf --out bill.xlsx
langrad office holdings holdings.csv --rates rates.csv --currency USD --out value.xlsx
langrad office research "What did the repair cost?" report.pdf notes.txt --out answer.md
```

- **Write**: names, numbers, dates and links from your wish must be in the draft. What is missing, changed or invented is listed below it. The model tries once more if something is wrong.
- **Invoice**: reads the lines and calculates everything again. No model is involved. Scanned pages cannot be read.
- **Holdings**: quantity times price, with your own rates. Prices or rates that are too old are shown and not counted. No model is involved. It is a calculation, not advice.
- **Research**: answers only from the documents you name. A sentence stays only if its numbers, quotes and links are in the passage that belongs to it. The rest is listed as removed. Different numbers for the same thing are pointed out.

## Limits

- Read every draft. The checks compare names, numbers, dates and links; they do not know whether the rest is right. A word that starts with a capital can be taken for a name by mistake.
- Small models write weak Bengali. Treat such drafts as a start.
- Small models often leave out something in research. An empty answer does not mean that the documents say nothing, so look at the passages as well.
- There is no web search and no mailbox.
