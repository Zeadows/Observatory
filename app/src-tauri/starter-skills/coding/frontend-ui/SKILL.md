---
name: frontend-ui
description: Use when writing or fixing HTML, CSS or the structure and layout of a web page or component.
group: coding
---
# Front-end UI

## Semantic HTML
- Use the element that means what it is: `header`, `nav`, `main`, `section`, `article`, `footer`, `h1`–`h6` in order, `ul`/`ol`, `table` for tables.
- One `h1` per page. Don't skip heading levels to get a font size. Size is CSS's job.
- `button` for actions, `a href` for going somewhere. Never a clickable `div`.

Bad:
```html
<div class="btn" onclick="save()">Save</div>
```
Good:
```html
<button type="button" id="save">Save</button>
```

## Accessible forms and buttons
- Every input has a visible `<label for>`. Placeholders are hints, not labels.
- Use the right input type: `email`, `number`, `tel`, `date`, `password`, plus `autocomplete`.
- Errors appear next to the field in text, linked with `aria-describedby`, not only as a red border.
- Icon-only buttons need an accessible name: `aria-label="Close"`.
- Images: meaningful `alt`, or `alt=""` for decoration.
- Everything works with the keyboard alone: Tab order follows the visual order.

## Responsive CSS
- Mobile first: base styles for narrow screens, `@media (min-width: …)` to add columns.
- Flexbox for one direction (a row of buttons, a toolbar). Grid for two-dimensional layouts (cards, page regions).
- Let content size things: `max-width`, `minmax()`, `clamp()`, `gap`. Avoid fixed pixel widths and heights on containers.
- No horizontal scroll at 320px wide.

Good:
```css
.cards {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(16rem, 1fr));
  gap: var(--space-4);
}
```

## CSS variables
- Put colours, spacing, radii and font sizes in custom properties on `:root`, and use them everywhere.
- Dark mode = redefine the variables, not every rule.

```css
:root { --bg: #fff; --text: #1a1a1a; --accent: #2457d6; --space-4: 1rem; }
@media (prefers-color-scheme: dark) { :root { --bg: #121212; --text: #eee; } }
```

## Focus states
- Never remove the outline without a replacement. Use `:focus-visible` for a clear ring.

Bad: `button:focus { outline: none; }`
Good:
```css
:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
```

## No layout shift
- Give images and embeds `width` and `height` attributes (or `aspect-ratio`) so space is kept before they load.
- Reserve space for content that appears later (messages, loading results) instead of pushing the page down.
- Don't change font size, weight or borders on hover; change colour or use `outline`/`box-shadow` instead.
- Load web fonts with a fallback of similar size, or use system fonts.

## Keep it simple
- Plain HTML and CSS before adding a framework or library.
- Respect `prefers-reduced-motion` for animations.
