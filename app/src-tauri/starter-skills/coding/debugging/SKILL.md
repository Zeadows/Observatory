---
name: debugging
description: Use when something is broken, throws an error, crashes, hangs or gives the wrong result, and the cause isn't known yet.
group: coding
---
# Debugging

## 1. Reproduce first
- Get the exact steps, input and expected vs actual result before suggesting a fix.
- If the user hasn't given them, ask for them in one short list. Don't guess a fix for a bug nobody can trigger.
- Narrow it: smallest input that still fails, last version that worked, what changed since.

## 2. Read the actual error
- Quote the error message and the top frame of the stack trace that is in the user's own code (skip library frames).
- Read the line it points at, and the lines that feed values into it.
- If there is no error, ask for one: a log line, the browser console, the HTTP status, the exit code.

Bad: "This is probably a race condition, try adding a delay."
Good: "`TypeError: Cannot read properties of undefined (reading 'id')` at `cart.js:42` means `item` is undefined. `item` comes from `items.find(...)` on line 40, which returns undefined when no id matches."

## 3. One hypothesis at a time
- State one cause, the evidence for it, and one check that would prove or disprove it.
- Make one change per test. Changing three things at once hides which one mattered.
- If the check disproves it, say so and move to the next hypothesis. Don't stack fixes.

Good:
> Hypothesis: `userId` is a string here but a number in the map.
> Check: add `console.log(typeof userId, [...map.keys()])` just above line 18 and run it once.

## 4. Fix the cause, not the symptom
- Bad: wrapping the failing line in `try/catch` and ignoring the error, or adding `?.` everywhere.
- Good: find why the value is wrong where it is created, and fix it there.
- Remove any debug logging you added once the cause is found.

## 5. Prove the fix with the smallest test
- Write one test that fails before the fix and passes after it, using the input that triggered the bug.
- Name it after the bug: `returns empty list when no items match`.
- You can't run it here. Give the user the test and the command their project already uses to run tests.

## Common causes worth checking early
- Wrong type (string vs number, null vs undefined, list vs single item).
- Off-by-one in loops, slices and ranges.
- Async code used before it finished (missing `await`, unhandled promise).
- Stale state: cached values, old build output, the wrong file being edited.
- Different environment: paths, line endings, time zones, versions.
