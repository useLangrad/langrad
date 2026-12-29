# What Langrad stores, and who sees it

Langrad keeps its data in one folder on your computer: `~/.langrad`, or the folder named in `LANGRAD_HOME`. On a Mac and on Linux the program closes `~/.langrad` to other users of the computer. If you chose another folder yourself, its permissions stay as you set them. There is no account, no telemetry and no crash report.

Saved chats, notes for the memory and what projects hold are encrypted with AES-256. Their key is in `chats.key` in the same folder, so this protects a copy of those files alone, not from somebody who can use your user account. Names of projects and files, corrections, the runs of a team and the other files are not encrypted. Switch on the disk encryption of your computer (FileVault on a Mac).

## On this computer

"Until you erase it" means that Langrad never deletes it by itself.

| Data | Where | Why | How long | See and erase |
|---|---|---|---|---|
| Saved chats: questions, answers, date, worker | `chats.db` | To continue and search them | Until you erase it | Chat page, Saved chats |
| The key that opens saved chats, notes and what projects hold | `chats.key` | To read them | Until you delete all data. Without it they cannot be read | Not shown |
| Notes for the memory, and the worker each is for | `chats.db` | They are given to the model with every saved chat they belong to | Until you erase it | Memory page |
| The last question and answer of `langrad ask` | `last.json` | So that `langrad correct` knows what you mean | Until the next `langrad ask` | Delete the file |
| Corrections: question, wrong and right answer, reason, whether training is allowed, and for code its source and test command | `corrections.db` | To train your worker, only if you allowed it | Until you erase it | Learning center, or `langrad corrections` |
| Which training used which correction (numbers only) | `corrections.db` | To tell you which versions learned from an erased correction | Stays after the correction is erased | Deleted with all data |
| Workers, their versions, dates, checksums and what you kept or undid | `workers.db` | To switch and undo versions | Until you delete all data | Workers page |
| Trained versions, unfinished night training and morning reports | `workers/` | To use, compare and undo versions | A refused version is erased at once, working files when the night is finished; the rest until you delete all data | Workers page |
| Suggested code changes: folder, your goal, file contents before and after, questions to the model, tests and steps | `changes/` | To show, apply and undo a change | Until you delete all data | Worker room |
| Record of what workers did: job, time, action, detail, result | `activity.db` | So that you can check it | Until you erase it | `langrad activity`, and `langrad activity --erase` |
| Projects: name, description, dates, members and their roles, allowed folders, tasks, what is linked, the rights you noted, and copies of files, notes and restored content | `projects.db` | To keep things together and search only there | Until you delete the project. Linked originals stay | Projects page |
| Names of people you share projects with on this computer, and whether they are blocked | `projects.db` | To decide what they may see | Until you delete all data | Projects page, Members |
| Team runs: goal, plan, steps, workers, outputs, limits, approvals, times. Text that looks like a secret is removed | `teams.db`, `team-runs/` | To show progress, and to continue after a stop | Until you delete all data | Worker room |
| Paired devices: the name a browser gave itself or you gave it, its public key, what it may do, when it was paired and last used | `devices.db` | To let in only these devices | Access ends when you remove it, or 30 days after the last use. The name and public key stay, so that the record can be read, until you delete all data | Devices and privacy page |
| The key of this computer for the sealed connection, and the secret for its place at the relay | `devices.db` | So that devices recognise this computer | Until you delete all data | Not shown |
| A pairing code, and browsers that ask for access | `devices.db` | To pair | A code works for 5 minutes. It is erased when it is used, replaced, cancelled or tried too often, and requests when the next one comes; an unused code stays in the file, without use, until then | Devices and privacy page |
| Record of devices: time, device, kind of request, result. Never the content | `devices.db` | So that you can check what they did | The newest 10,000 entries | Devices and privacy page |
| Watched public addresses with your names and limits, balances and events, token names, and the chain service you chose (its address can hold a key) | `watch.db` | To tell you about changes | Events go when you remove the address; token names and the service stay until you delete all data | Crypto watch page |
| Downloaded models | `models/` | To answer without internet | Until you delete them | Models list |
| Safety copies of the databases above | `copies/` | To repair damage, and to go back after an update | Copies made before an update: 30 days. Others until you erase them. What you erase elsewhere can still be in a copy | Devices and privacy page |
| Version that last used the data, and unfinished repairs of it | `data.json`, `unfinished.json` | So that an update cannot harm data | Until you delete all data | Not shown |
| Address of the relay you chose, whether access from elsewhere is on, and the last state of the connection | `remote.json`, `remote-status.json` | To connect to the relay | Until you change it | Devices and privacy page, or `langrad remote status` |
| Settings, nightly times with the last result, and which news was already shown | `app.json`, `nights.json`, `told.json` | So that they stay after a restart | Until you change them | Settings page |
| What the program wrote during the last nights | `workers/NAME/night.log` | To find out why a night failed | Started anew when it is longer than 1 MB | Open the file |
| Place and size of the window | `window.json` | To open it there again | Until you delete all data | Not shown |
| Installed and earlier versions of the program | `updates/`, only in copies with updates | To update and go back | Until a later update replaces them | Settings page |
| Chosen language | `language` | To show the pages in it | Until you change it | Menu |
| Mark that everything is stopped, and empty lock files | `stopped`, `paused`, `*.lock` | So that nothing starts after a stop | Until work is allowed again | Devices and privacy page |

Outside this folder:

| Data | Where | How long |
|---|---|---|
| A copy of a project while its tests run. Files that look like secrets are left out | The temporary folder of the system, closed to other users | Erased when the repair ends or is stopped. After a crash it can remain until the system clears that folder |
| The nightly start time, worker name, folder and program path, if you switched it on | `~/Library/LaunchAgents/langrad.night.*.plist` on a Mac | Until `langrad nights off` |
| The entry that starts Langrad when you log in, if you switched it on | `~/Library/LaunchAgents` on a Mac, the autostart folder on Linux, the list of the system on Windows | Until you switch it off in the settings |
| Models for the trial inside a web browser, if you used it | The storage of that browser | Until you delete them on that page or clear the data of the site |
| Files you export | Where you save them | You decide. An export is not encrypted |

Before chats, notes and corrections are saved, text that looks like a password or key is replaced by `[removed secret]`. This finds common forms only. Suggested code changes are saved as they are, because they must be restored exactly.

Erased text is overwritten in the database, not only marked as deleted. Backups that you or your system made, such as Time Machine, still contain it.

A **temporary chat** is not saved, does not use the memory, and cannot be corrected. It exists in the open page and in the working memory of the program.

Erasing a correction does not remove what a finished version learned from it. Langrad names those versions, so you can undo or refuse them.

## What leaves this computer, and who receives it

| When | Who | What they get |
|---|---|---|
| You download a model, or add one from Hugging Face | The site named in the model list, or Hugging Face | The files you ask for and your internet address |
| You share a worker, or talk to a shared one | Public relays, or relays you choose | Public keys, times, sizes and internet addresses, not the words. In the public list also its name and first words. Whoever shares a worker can read what visitors ask |
| You use a market for workers | The market you chose | What you look for, your account there, the system of this computer and your internet address. When you hand in a worker: its trained file, your texts, the test result and which model it is based on, not your corrections. The file can repeat what it learned |
| You look into a token, or use the public registry | The chain service of Robinhood Chain | The addresses you ask about and your internet address. An entry in the registry is public for ever |
| You launch a coin | Pons | The details of the coin, its picture, your Pons key and your internet address |
| An address is watched | The chain service, by default the public service of Robinhood Chain | The watched addresses and your internet address |
| Looking for updates is on, once a day, or you press the button. Only in copies with updates set up | The update server of that copy | Your internet address and the request for the newest version |
| A paired device is used | The relay chosen for this computer | Sealed messages it cannot read, their size and time, the address of the meeting place, and the internet addresses of both sides. During pairing also the first half of the code, never the whole code |
| A paired device is used | Your own device | What you may see there: chats, notes, workers, corrections, changes and watched addresses. If you allowed work, also answers and progress |

Apart from what the table names, questions, answers, code, files, notes and training never go to these services in a form they can read. Without a relay set up for this computer, no paired device can connect and nothing is sent.

The relay keeps everything in memory only, and for at most about a minute. It writes no names, addresses or content to its log.

## In the browser of a paired device

| Data | Where | Why | How long |
|---|---|---|---|
| The key of this browser, the public key and meeting place of the computer, the address of the relay, the name you gave the computer, the last use | The browser's own database, encrypted | To connect again without a new code | Until you press "Forget this computer", the computer ends the access and the browser tries to connect, or you clear the data of the site |
| Chats and progress on screen | Memory of the open page | To show them | Until the page is closed |

The encryption key is made so that the browser does not give it out, not even to the page. This protects against somebody who only copies the text of the store. It does **not** protect against:

- somebody who can use the unlocked device;
- a harmful browser extension;
- a changed page from the web server the page comes from;
- somebody who takes over the whole user account of that device.

If a device is lost, remove it on the Devices and privacy page. It is locked out at once, also in the middle of a session. If the browser cannot store the key, for example in a private window, the page says so and the access ends when it is closed.

Pairing is safe only if you really compare the two numbers. If they differ, refuse.

## Take your data with you

- **Devices and privacy, Save my data**: one readable JSON file with chats, notes, corrections, workers, code changes, watched addresses, devices, their record, settings, and lists of your projects. Whatever could not be read is named in the file and on the page.
- **Projects, Export**: one file for a whole project, with its files. It can be restored, and says what was left out.
- Models and trained versions are ordinary files in the folder above.

None of these files are encrypted. The [encrypted backup](backup.md) is another way, off until you set it up.

## Erase everything

Devices and privacy, Erase data, removes chats, notes, corrections, projects you own, watched addresses, the access of devices, and safety copies, each only if you choose it. To erase all the rest too:

1. Switch off nightly learning (`langrad nights off WORKER`) and the start at login (Settings).
2. Close Langrad on this computer.
3. Delete the folder `~/.langrad`, or the one in `LANGRAD_HOME`.
4. On paired devices, press "Forget this computer".

Exported files and backups of your computer are not in that folder.

The [backup](backup.md), [keys for other programs](api.md), [workflows](automation.md), [shared workers](sharing.md), [pictures and speech](speech-and-pictures.md) and [tokens](tokens.md) keep their own files in the same folder; their pages say more. Accounts do not exist.
