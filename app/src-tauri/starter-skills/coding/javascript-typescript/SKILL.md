---
name: javascript-typescript
description: Use when writing or changing JavaScript or TypeScript code, in the browser or in Node.js.
group: coding
---
# JavaScript and TypeScript

## Modern basics
- `const` by default, `let` when it changes, never `var`.
- ES modules (`import`/`export`) unless the project uses CommonJS. Match it.
- Strict equality `===`. Optional chaining `?.` and `??` only where a value really can be missing.
- Prefer small pure functions and early returns over deep nesting.

## Types at the edges
- Check data where it enters: user input, `JSON.parse`, API responses, files, URL parameters. Inside, trust your types.
- In TypeScript, **no `any`**. Use `unknown` and narrow it, or write the real type.
- Name types for data that crosses a boundary (`type Order = { id: string; total: number }`).
- Don't silence the compiler with `as` casts or `// @ts-ignore`. Fix the type.

Bad:
```ts
const data: any = await res.json();
return data.items[0].price;
```
Good:
```ts
type Item = { price: number };
const data: unknown = await res.json();
if (!isItemList(data) || data.length === 0) throw new Error('No items in response');
return data[0].price;
```

## async/await and errors
- `await` every promise, or return it. A forgotten promise means errors vanish.
- Check `res.ok` after `fetch`. A 404 or 500 does not throw by itself.
- Catch errors where you can do something useful (show a message, retry, clean up). Don't catch and ignore.
- Throw `Error` objects with a clear message, never strings.
- Run independent work in parallel with `Promise.all`; await one by one only when each step needs the previous result.

Bad:
```js
fetch('/api/save', { method: 'POST', body }).catch(() => {});
```
Good:
```js
const res = await fetch('/api/save', { method: 'POST', body });
if (!res.ok) throw new Error(`Save failed: ${res.status}`);
```

## Safe DOM updates
- Put text on the page with `textContent` or by creating elements. **Never** `innerHTML` with user input or data from a server or model.
- Build attributes with `setAttribute` or properties, not string concatenation.
- Only allow `http:`, `https:` or `mailto:` in links you build from data.

Bad:
```js
list.innerHTML += `<li>${comment.text}</li>`;
```
Good:
```js
const li = document.createElement('li');
li.textContent = comment.text;
list.append(li);
```

## Node.js
- Use `node:` built-ins (`node:fs/promises`, `node:path`) before adding packages.
- Build paths with `path.join`. Never join user input into a path without checking where it ends up.
- Read secrets from environment variables, never from source code.

## Avoid
- Mutating function arguments or shared objects unexpectedly.
- `==`, implicit globals, and `for...in` over arrays.
- Date maths by hand. Use the platform's date tools, and be explicit about time zones.
