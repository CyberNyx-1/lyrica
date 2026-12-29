# Lyrica

Lyrica makes lyric videos on a Windows computer. You choose a song, add its lyrics and a few pictures,
and Lyrica saves a video in which the words appear in time with the music.

It's free, with no accounts, no ads and no watermark. Nothing in it is locked.

## Download and open

1. Go to the [latest release](../../releases/latest) and download `lyrica.exe` (about 20 MB).
2. Double-click it. There is nothing to install.

You need a 64-bit version of Windows. Lyrica has only been tested on Windows 11.

### Windows will probably warn you

Lyrica isn't digitally signed, because a signing certificate costs money. The first time you open it,
Windows may show a blue box that says "Windows protected your PC". To go on, click **More info**, then
**Run anyway**. Only do this if you downloaded Lyrica from this page.

Each release lists a SHA-256 code for the file. To check your download, open PowerShell in its folder
and compare the result of `Get-FileHash lyrica.exe`.

## Make your first video

1. **Choose a song.** Click the notes at the top, or drop a song on the window. To start from a video and
   use its sound, click the camera instead. No song at hand? Click "or try it with the sample song".
2. **Add the lyrics.** Lyrica can look them up for you (see below). You can also paste them, open a lyrics
   file or type them. Press Enter inside a line for a second row.
3. **Time the lines.** Lyrics that come with times are ready. For the others, open the Lyrics panel, click
   **Tap to time** and press Space as each line starts. Press E when a line ends before a pause.
4. **Add pictures.** Use the picture, video clip and GIF signs at the top. The first one covers the whole
   song. Each later one starts at the playhead and stays until the next.
5. **Pick a look.** The first tool under the preview has 14 looks. The pencil changes the font, size,
   colors, movement and place of the words.
6. **Click Make video**, choose the shape and quality, and click **Make it**.

On the three tracks at the bottom you can drag lines and pictures to move them, or drag their edges to
make them shorter or longer. Space plays and pauses, Ctrl+Z undoes, and Ctrl+S saves.

## Files it can open

| For | Types |
|---|---|
| Songs | MP3, M4A, AAC, WAV, FLAC, OGG |
| Lyrics | LRC and SRT (with times), TXT |
| Pictures | PNG, JPG, WebP, BMP, GIF |
| Video clips | MP4, MOV, M4V, AVI, WMV, 3GP |
| Your own fonts | TTF, OTF |

Video clips are read with the decoders in Windows, so a clip that Windows can't play may not open.
If a lyrics file with the same name as the song is next to it, such as `song.mp3` and `song.lrc`, it's
used straight away.

Videos are saved as MP4 (H.264 picture, AAC sound) in 16:9, 9:16, 4:5 or 1:1, in HD, Full HD or 4K, with
24, 30 or 60 pictures a second.

## What goes over the internet

Only lyrics searches. When you add a song or click **Search lyrics**, Lyrica asks
[LRCLIB](https://lrclib.net), a free lyrics database. It sends:

- the song's title, artist, album and length
- the name and version of Lyrica
- a contact that you type in yourself: a web link or an email address

LRCLIB asks every app for that contact. Nothing is sent until you give one, and a web link keeps your
email private. Like any website, LRCLIB also sees your internet address.

Your songs, pictures and videos are never uploaded. To stop the automatic searches, untick **Search when
I add a song** in the Lyrics panel. Everything except the search works without internet.

If a project uses files on another computer in your network, Lyrica asks before it opens them.

## Where your files are

| What | Where |
|---|---|
| Finished videos | `Videos\Lyrica` |
| Projects | `Documents\Lyrica\Projects` |
| Songs and pictures from a copy you brought back | `Documents\Lyrica\Media` |
| Your contact and other choices | `Documents\Lyrica\settings.json` |

Anything you delete under My projects or My videos goes to the Recycle Bin. To remove Lyrica, delete
`lyrica.exe`, and these folders if you no longer want what's in them.

## Known limits

- Windows only, and the window is in English.
- A project remembers where its songs and pictures are but doesn't contain them. If you move or delete
  those files, the project can't find them. **Copy projects** in the menu puts everything in one file.
- Projects aren't saved automatically. Lyrica asks before you close one with unsaved changes.
- The sound of video clips isn't used, except when you start from a video.
- Lines in right-to-left languages, such as Arabic and Hebrew, show their words in the wrong order.
- Emoji in lyrics have no colors, and some are missing.
- Songs can be up to three hours long, and lyrics up to 5,000 lines.
- LRCLIB doesn't know every song, and its lyrics and times can be wrong.
- Not yet tried: FLAC and OGG songs, full-length songs from start to finish, and clips filmed on a phone.

Please only publish videos with songs, lyrics and pictures you're allowed to use.

## Build it from source

This has been done on Windows 11 with Rust 1.101 for `x86_64-pc-windows-gnu`, and nothing else has been
tried. That version of Rust also needs `dlltool.exe`, which comes with [MSYS2](https://www.msys2.org).
Lyrica expects it at `C:\msys64\ucrt64\bin\dlltool.exe`; change the path in `.cargo\config.toml` and
`release.ps1` if yours is elsewhere.

```powershell
cargo test        # runs the tests
cargo build       # makes target\debug\lyrica.exe
.\release.ps1     # makes the program to share: target\publish\release\lyrica.exe
```

[SECURITY.md](SECURITY.md) explains how Lyrica treats files from other people.
[CREDITS.md](CREDITS.md) lists the fonts and libraries it uses and their licences.
