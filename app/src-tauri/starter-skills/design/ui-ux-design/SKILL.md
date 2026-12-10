---
name: ui-ux-design
description: Use when designing or critiquing a screen, layout, user flow or the wording in an interface.
group: design
---
# UI and UX design

## Clear hierarchy
- Decide the one thing a person must see first on the screen. Make it the largest or strongest element. Everything else steps down.
- Use size, weight, colour and space to show importance, in that order. Not everything can be bold.
- Group related things together and put more space between groups than inside them.

## One main action per screen
- One primary button (filled, accent colour). Other actions are secondary (outline) or plain links.
- Put the main action where the eye ends up: below the form, or bottom right of a dialog.
- Destructive actions are never the primary style and always say what they destroy.

Bad: three filled buttons "Save", "Export", "Delete" side by side.
Good: filled "Save changes", outline "Export", red text link "Delete project…" set apart.

## Spacing and type scale
- Use a spacing scale (4, 8, 12, 16, 24, 32, 48) instead of random values.
- Use a small type scale (for example 14, 16, 20, 24, 32). Body text 16px or larger, line height about 1.5, lines about 45–75 characters wide.
- Align things to a few shared edges. Ragged alignment looks broken.

## Contrast and accessibility
- Text contrast at least 4.5:1 (3:1 for large text and icons). Grey-on-grey placeholder text usually fails.
- Never use colour alone to show meaning. Add text or an icon ("Error:", ✓).
- Touch targets at least 44×44px. Visible focus for keyboard users.
- Respect reduced-motion settings. Avoid flashing.

## Every state, not just the happy one
Design each of these for every screen that shows data:
- **Empty:** explain what goes here and give the action that fills it. Bad: a blank table. Good: "No projects yet. Create your first project to get started." plus a button.
- **Loading:** show a skeleton or spinner where the content will appear, sized like the content so nothing jumps.
- **Error:** say what happened, in plain words, and what to do next. Keep the user's input.
- **Partial or too much:** one item, a very long name, a thousand items.
- **Success:** confirm briefly, near where the action happened.

## Plain-English microcopy
- Buttons say what they do, as a verb: "Save changes", "Send invoice". Not "OK", "Submit", "Yes".
- Errors explain and help. Bad: "Error 422: validation failed." Good: "That email address is missing an @. Check it and try again."
- Use the user's words, not internal jargon or database field names.
- Be short. Cut "please", "simply", "just" and exclamation marks.
- Confirm dialogs repeat the action: "Delete 3 photos?" with buttons "Delete photos" and "Cancel".

## Before calling a design done
- Can a first-time user tell what this screen is for in five seconds?
- Is the main action obvious?
- Does it work at phone width and with the keyboard?
- Are empty, loading and error states designed?
