# Testing Observatory on Linux

Thank you for trying this. Observatory is a private AI assistant: you chat with an AI model
that runs on your own computer, through a free program called **Ollama**. Nothing you type is
sent to the internet. This is the first Linux version, so some things may not work yet. Your
notes are exactly what helps.

This guide assumes Ubuntu (22.04 or newer) on a normal x86_64 computer. You don't need to know
anything about AI.

## What you get

Two files and a checksum list. You only need one of the two:

| File | What it is |
|---|---|
| `Observatory_X.Y.Z_amd64.deb` | An installer for Ubuntu. Easiest. |
| `Observatory_X.Y.Z_amd64.AppImage` | One file you run directly, nothing installed. |
| `SHA256SUMS.txt` (or `SHA256SUMS-linux.txt`) | Fingerprints to check the download wasn't damaged or swapped. |

## 1. Check the download (one minute, worth it)

Open a terminal (**Ctrl+Alt+T**), go to the folder with the files, and run:

```
cd ~/Downloads
sha256sum Observatory_*_amd64.*
```

Each long code it prints must match the line with the same file name in the checksum file. If
one doesn't match, stop and tell the person who sent it.

## 2. Install or run it

**The .deb (recommended):**

```
sudo apt install ./Observatory_X.Y.Z_amd64.deb
```

It asks for your password. Then find **Observatory** in your apps.

**Or the AppImage:**

```
sudo apt install libfuse2
chmod +x Observatory_X.Y.Z_amd64.AppImage
./Observatory_X.Y.Z_amd64.AppImage
```

(`libfuse2` is something Ubuntu needs for any AppImage; you install it once.)

## 3. First start: the setup

A setup opens by itself. Pick **Recommended**. It:

1. **Checks this computer.** You'll see "No NVIDIA graphics card found". That is expected on a
   MacBook: models run on the processor instead. It works, just more slowly, so the setup
   suggests small models.
2. **Ollama.** If Ollama is already installed, it says so, and you can turn it on with one
   button. If not, it shows a command with a **Copy** button:

   ```
   curl -fsSL https://ollama.com/install.sh | sh
   ```

   Paste it into a terminal and press Enter. It asks for your password because it installs
   Ollama for the whole computer and sets it up to start by itself. **Observatory never runs
   this command for you.** Then go back to the setup; it notices by itself.
3. **First model.** Pick one of the small ones it suggests (about 1 to 2 GB) and press its
   Download button. Wait for it to finish.
4. The rest are ordinary preferences, and a short tour.

## 4. What to try

Please try these and note what happens (a screenshot helps):

- [ ] Send a message in **Chat** and get a reply. Is it readable? How long did it take?
- [ ] Ask for a list or some code in the reply (Markdown). Does it look right?
- [ ] Attach a small PDF or text file to a message (the attach button by the message box, or drag the file in).
- [ ] **Ctrl+K** (the command palette) and **Ctrl+F** (find in the chat).
- [ ] **Settings**: change the theme, text size, and type in Settings' search box.
- [ ] **Settings › General › Local AI**: turn it off, then on. Does the state change?
- [ ] **Settings › Data › Back up now**: choose a folder (a window to pick it should open). Did
      it work, or what did it say?
- [ ] Click a web link in a reply: it should open in your browser.
- [ ] **Monitor**: the processor and memory graphs. (No graphics card graphs on your machine;
      that's expected.)
- [ ] Close Observatory and open it again: are your chats still there?
- [ ] Anything that looks broken, cut off, too small, or confusing.

Some actions ask you to confirm in a small window first (for example a stricter permission).
If such a window **never** appears and the action is just refused, please note that: it is a
known risk on Linux.

## 5. If Ollama was already running

On Linux, Ollama's installer sets it up as a **system service** that starts with the
computer. Observatory sees that and leaves it alone: **Turn off** in Observatory only unloads
the models from memory to free it. To stop Ollama completely, run this in a terminal (it may
ask for your password):

```
systemctl stop ollama
```

Observatory never runs that for you.

## 6. Where things are (for your report)

- Your chats, settings and the log: `~/.local/share/com.zead.observatory/`
- The log file: `~/.local/share/com.zead.observatory/logs/observatory.log`. It never contains
  your messages or the AI's replies; your home folder is written as `~`. Please attach it to
  your report.
- **Settings › General › About Observatory** shows the version and has a button for the log folder.

## 7. Removing it

- The .deb: `sudo apt remove observatory`
- The AppImage: delete the file.

Neither removes your chats and settings. To remove those too, delete the folder
`~/.local/share/com.zead.observatory/`.

## Known limits of this first Linux version

- **No automatic updates.** Settings › General › Updates can check whether a newer version
  exists and open the releases page, but you download and install new versions yourself.
- **No one-click Ollama install** (you run Ollama's own command, as above).
- **Developer mode** works with folders inside your home folder, such as
  `/home/you/Projects/MyProject`. It refuses your whole home folder, system folders (`/etc`,
  `/usr`, `/tmp`…), hidden folders (names starting with a dot, such as `~/.config`), whole
  drives under `/mnt` or `/media`, and network folders. Files and folders whose names start
  with a dot are never shown to the model.
- **"Import from LOCAL"** is hidden: LOCAL is a Windows program.
- **Only NVIDIA graphics cards** are measured. On other machines the graphics card simply
  isn't shown.
- Observatory checks Ollama's program before starting it: it must belong to you or to the
  system, no other account may be able to change it, and it must be Ollama's own program (not
  a script that starts it). Ollama's normal installer passes this.
- **"Stop local AI when Observatory closes" is always on.** An Ollama that Observatory started
  always stops when Observatory closes (Settings › Local AI shows "Always on" and why). An
  Ollama that runs as a system service is never stopped by Observatory.
- **Licences:** the AppImage carries system libraries (GTK, WebKitGTK and others, several
  under the LGPL). Their list, licences and where to get their source are in
  `THIRD-PARTY-SYSTEM-LIBRARIES.md`, inside the AppImage under `usr/lib/Observatory/` (the
  .deb installs it in `/usr/lib/Observatory/` too, but uses your system's libraries).
