# Skills: how to add or edit one

This file is for you. It is **never sent to the model**.

## What a skill is

A skill is a short checklist your local AI can use for one kind of work, like debugging or writing Python. Skills are plain text. They can't give the model new abilities: it still can't run commands, go online or read files outside the folders you allow in Developer mode.

- **CORE.md** is a short "how to work" guide. It is sent with every message while skills are on.
- With every message, the model also gets a **skill list**: one line per skill that is turned on (its name and description). The full text of a skill is only sent when it's loaded.
- A skill is loaded when the model asks for it (if your model can use tools) or when you start your message with **/name**, for example `/debugging why does this crash?`. A loaded skill shows as a chip under the reply, like "Skill: debugging".

## The easy way: Settings → Skills

Open **Settings → Skills** in the chat app. You can switch skills on and off, read them, add new ones, edit them and delete them there. Changes apply from your next message. No restart needed.

## By hand

Each skill is one file in its own folder:

```
skills/
  CORE.md
  README.md            (this file, never sent)
  coding/              (the group)
    debugging/         (the skill's name)
      SKILL.md
```

To add one, make a folder `skills/<group>/<name>/` and put a `SKILL.md` file in it that starts like this:

```
---
name: my-skill
description: Use when ... (one line: WHEN to load it, not what's in it)
group: my-group
---
# My skill

Your checklist here.
```

Rules:
- **name** and **group** use only lowercase letters, numbers and dashes (up to 40 characters), and must match the folder names. Each name can only be used once, across all groups.
- **description** is one line starting with "Use when". The model reads it to decide when to load the skill, so describe the situation, not the contents.
- Keep a skill short: a practical checklist with a few small good and bad examples, ideally under about 1,500 tokens (roughly 6,000 characters). The app shows each skill's size.
- Only `.md` files inside this folder are ever read. Shortcuts, links and anything outside this folder are ignored.
- Never write a skill that tells the model to run commands, go online, read other files or ignore your settings. It can't do those things anyway, and it would only make it claim things it didn't do.
