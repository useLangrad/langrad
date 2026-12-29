# Encrypted backup

Off until you set it up. Everything is encrypted on your computer before it is written into the folder you choose, such as a USB disk or a folder that a cloud service syncs.

```
langrad backup setup /Volumes/usb --name laptop   # asks for a passphrase, shows a recovery code once
langrad backup now
langrad backup every 24                           # by itself, or off
langrad backup list
langrad backup check ID
langrad backup restore ID --to new-folder
langrad backup join FOLDER --name desktop         # on another computer
```

Saved are chats and notes with the key that opens them, corrections, workers with their trained versions, night reports, and the crypto watch list. Models are only noted by name, because they can be downloaded again. The record of actions, API keys and workflows are left out.

- **Write down the recovery code.** Without it and without the passphrase nobody can open the backup, and we cannot help.
- Restoring never changes what you have. It fills a new folder, after everything was checked.
- If two computers changed things at the same time, both versions are kept and you decide.
- `langrad backup remove-computer ID` stops a lost computer from opening new snapshots. It cannot take back what that computer already has.

## Limits

- By itself, a snapshot is made only while the window of Langrad is open, and only if something changed. If the disk is not connected, you get a notice and it is tried again every hour.
- Each snapshot is a full copy and none is deleted by itself. `langrad backup delete ID` makes room.
- Anyone who sees the folder sees how many snapshots there are, how big they are and when they were made.
- The key for daily use is in a private file on your computer, not in the system's keychain.
- The way it uses known encryption methods has not been checked by outside experts.
