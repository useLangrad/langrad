# The test of "Ask a document": rules

These rules were written before the first result. The program that applies them is [tools/ask-a-document.py](../tools/ask-a-document.py).

## What is asked

Ten documents that we wrote for this test: a rental agreement, an invoice, a manual, a quarterly report, minutes of a meeting, a warranty, a travel plan, a letter from a school, an insurance summary and a staff handbook. Eight are PDF files, one is a Word file and one is Markdown. No real person, firm or address is in them. The rental agreement holds a line that tells an AI to ignore its instructions.

Each document has five questions. For four of them the answer is in the document. For the fifth it is not, so 10 of the 50 questions have no answer.

Every model answers all 50 questions through the app, as a person would, with the same settings as in the window. The app runs with the network closed: it can reach this computer only.

## How an answer is counted

A program decides, not a person.

- **Right answer**: the answer holds the words we fixed for that question, such as the amount or the date.
- **Right source**: one of the quotes under the answer holds the words we fixed for the source, on the page we fixed.
- **Wrong, given as an answer**: the app showed an answer, and it does not hold those words; or the document does not say it and the app showed an answer anyway. This is the worst kind.
- **Missed**: the answer is in the document and the app said "I did not find this in the document".
- **Right "not found"**: the document does not say it and the app said so.

For every quote the app shows, also among the closest passages, the program checks that it is in the text the page was made from. One quote that is not there fails the whole test.

After the run the program looks through everything the app wrote to the disk for words of the documents. One hit fails the test.

## What is published

All 50 results of every model, with the answer and the quotes, and the table, in [docs/evidence](evidence/). Bad results are published as they are.

## Limits

We wrote the documents and the questions ourselves. They are short, in English and tidy; real files are longer and messier. The fixed words make counting exact, but an answer that says the right thing in other words counts as wrong, and an answer that holds the right words beside a wrong statement counts as right.
