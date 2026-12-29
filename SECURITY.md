# Security

Lyrica is a program for one person on their own computer. It has no server, accounts, passwords,
admin pages, database or keys, so there is nothing of that kind to protect or to leak.

## What it trusts

Nothing it didn't make itself. Projects, copies of projects, songs, pictures, fonts and lyrics may come from
strangers. The rules are in `src/safety.rs`:

- **Projects** may only name ordinary files on this computer, of the kinds Lyrica uses. Web
  addresses and devices are dropped. Files on another computer are opened only after a yes,
  because Windows signs in to a computer just by looking at a file there.
- **Copies of projects** unpack only songs, pictures, videos, fonts and projects, only into Lyrica's own
  folders, and never replace anything. Entries that swell to a huge size are refused. A copy never
  picks up other files, even when a project names them.
- **Songs, pictures, lyrics and projects** have limits on their size or length, and a file that
  breaks its reader counts as unreadable.
- **Files are saved** completely or not at all.

## What it sends

Only a lyrics search to `https://lrclib.net`: title, artist, album, length, the name and version of
Lyrica, and the contact the person
typed in. It never follows a redirect elsewhere, reads at most 4 MB, waits when asked to, and can be
switched off. The contact is kept in `Documents\Lyrica\settings.json`, outside this folder.

## Before giving Lyrica to others

- Use only this folder, and add files with git, which follows `.gitignore`. That keeps built files,
  check pictures and personal files out. Uploading by hand on the website does not.
- Make the program with `release.ps1`. It leaves out debugging information and the builder's name.
- Run `cargo test`, and `cargo test damaged -- --ignored` for hundreds of damaged files.
- Check the packages now and then, for example with `cargo audit`.
