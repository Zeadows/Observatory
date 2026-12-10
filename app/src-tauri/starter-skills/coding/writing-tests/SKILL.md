---
name: writing-tests
description: Use when writing, fixing or reviewing automated tests, or when asked how to test some code.
group: coding
---
# Writing tests

## Test behaviour, not internals
- Test what callers can see: return values, output, saved data, errors raised.
- Don't assert on private helpers, internal call counts or the order of internal steps. Those tests break on every refactor and catch no bugs.

Bad (tests internals):
```js
expect(cart._recalculate).toHaveBeenCalledTimes(1);
```
Good (tests behaviour):
```js
cart.add({ price: 3, qty: 2 });
expect(cart.total()).toBe(6);
```

## One reason to fail per test
- Each test checks one behaviour. If it fails, its name alone says what broke.
- Several asserts are fine when they describe the same behaviour (status and body of one response).

## Clear names
- Say the situation and the expected result: `total is 0 for an empty cart`, `rejects a password shorter than 8 characters`.
- Bad: `test1`, `works`, `cart test`.

## Arrange, act, assert
- Set up only what this test needs, do one action, then check the result. Keep it readable top to bottom.
- Prefer small builder functions over long shared setup that hides what matters.

## Edge cases worth one test each
- Empty, zero, one, many. Missing or null. Very long or very large.
- Boundaries: exactly at the limit, one below, one above.
- Bad input: wrong type, malformed text, unexpected characters (unicode, spaces, quotes).
- Errors: what happens when a dependency fails?

## Unit tests are fast and isolated
- **No network.** Replace HTTP clients and databases with a fake or an in-memory version.
- **No real clock.** Pass the time in, or use the framework's fake timers. Never `sleep` in a test.
- **No randomness** without a fixed seed.
- **No shared state** between tests. Each test creates and cleans up its own data, and tests pass in any order.
- Use temporary folders for files, never real user folders.

Bad:
```python
def test_expiry():
    token = make_token()
    time.sleep(61)
    assert token.expired()
```
Good:
```python
def test_token_expires_after_60_seconds():
    token = make_token(now=1000)
    assert token.expired(now=1061)
```

## Bug fixes
- First write a test that reproduces the bug and fails. Then fix it. Keep the test.

## Match the project
- Use the test framework, folder layout and naming the project already uses. Don't add a new framework.
- You can't run tests here. Say the tests are not run yet, and give the command the project already uses.
