# Ask a document: 50 questions, 31 December 2026

Rules were fixed beforehand in [ask-a-document-test.md](../ask-a-document-test.md). This is the first run, with nothing changed after it. All answers were given on an Apple M4, through the app, with the network closed. Every result is in [2026-12-31-ask-a-document.jsonl](2026-12-31-ask-a-document.jsonl).

| Model | Right answer, of 40 | Right source, of 40 | Wrong, given as an answer, of 50 | Missed: said "not found", of 40 | Right "not found", of 10 | Errors |
|---|---|---|---|---|---|---|
| qwen3-1.7b | 38 | 39 | 3 | 0 | 9 | 0 |
| qwen3-0.6b | 37 | 37 | 10 | 0 | 3 | 0 |

- **Quotes word for word:** all 126 quotes that the app showed are in the text their page was made from.
- **Nothing kept:** after the run, no word of the documents was in any file the app wrote.
- **Network closed:** the app ran in a closing that lets it reach this computer only; the same closing stopped a test connection to the outside.
- **Speed:** 3.8 seconds a question with qwen3-1.7b and 1.7 with qwen3-0.6b, on average.

**What went wrong.** The check proves that an answer is in the document. It does not prove that the answer fits the question. For a question the document does not answer, the smaller model often repeats a true sentence that shares a word with the question, and the app shows it as an answer with its source. qwen3-0.6b did this for 7 of the 10 questions without an answer, qwen3-1.7b for 1. Both models also joined two facts into a new one ("The new oven cost 61,000 euros": the oven and the amount are both in the report, in different sentences).

The answers that were wrong and shown as answers:

| Model | Document | Question | Shown answer |
|---|---|---|---|
| qwen3-1.7b | quarterly-report.pdf | What price rise is planned for bread? | The price rise for bread is planned for 1 November 2026. |
| qwen3-1.7b | quarterly-report.pdf | How much did the new oven cost? | The new oven cost 61,000 euros. |
| qwen3-1.7b | choir-trip.pdf | When is the concert? | The concert is on Wednesday, 14 October. |
| qwen3-0.6b | quarterly-report.pdf | What price rise is planned for bread? | The price rise for bread is planned for 1 November 2026. |
| qwen3-0.6b | quarterly-report.pdf | How much did the new oven cost? | The new oven cost 61,000 euros. |
| qwen3-0.6b | garden-club-minutes.pdf | Who was elected as the new treasurer? | The treasurer reported that the club had 3,240 euros at the end of 2025. |
| qwen3-0.6b | warranty.docx | What is the phone number of the service centre? | The warranty for the rubber seals and the filter is 6 months. The warranty does not cover damage by frost, by running the pump dry, or by sand in the water. A r |
| qwen3-0.6b | choir-trip.pdf | At what time does the flight to Lisbon leave? | The flight to Lisbon leaves at 5:45. |
| qwen3-0.6b | choir-trip.pdf | Which airline does the group fly with? | The group flies with airline TL 418. |
| qwen3-0.6b | school-letter.pdf | What is on the lunch menu in the first week? | The lunch menu in the first week includes lunch at 8:15 and 12:45. |
| qwen3-0.6b | household-insurance.pdf | Within how many days must a damage be reported? | After a burglary, tell the police at once and send us a list of what was stolen within 14 days. |
| qwen3-0.6b | household-insurance.pdf | Is damage to glass windows insured? | Damage to glass windows is insured up to 55,000 euros. |
| qwen3-0.6b | staff-handbook.md | How much is the pay for one hour? | The pay for one hour is 38 hours a week, which includes 45 minutes of lunch break. The pay for one hour is 38 hours a week, which includes 45 minutes of lunch b |

Three of these are counted as wrong by the fixed words although a person may accept them: "When is the concert?" was answered with the day and not the hour, and "What price rise is planned for bread?" with the date and not the amount.

**What it means.** Read the quote under every answer: it is always the document's own sentence, and it shows at once when an answer does not fit the question. For documents, use the larger model.

**Limits.** We wrote the ten documents and the questions ourselves. They are short, tidy and in English. Only the two chat models installed on the test computer were tried.
