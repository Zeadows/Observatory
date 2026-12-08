---
name: code-review
description: Use when asked to review, check, critique or improve code, a diff or a pull request.
group: coding
---
# Code review

## Order of attention
1. **Correctness:** does it do what it claims for every input, including empty, missing, huge and malformed ones?
2. **Security:** untrusted input reaching SQL, shell, file paths, HTML or eval; secrets in code; missing auth checks; unsafe deserialisation.
3. **Failure handling:** errors swallowed, resources not closed, partial writes, retries without limits.
4. **Readability:** naming, structure, duplication, dead code. Only after the above.
5. Style nits last, and only if the project has no formatter.

## How to report
- Point at exact lines: `file.py:42` or quote the line. Never "somewhere in the loop".
- Rank findings by how much they matter: **Must fix** (bug or security hole), **Should fix** (likely problem), **Consider** (optional).
- For each finding: what is wrong, a concrete input or situation where it fails, and the fix.
- Keep each finding short. One finding per issue.
- If something is fine, don't list it. If you are unsure, say "Check:" rather than stating it as a bug.
- Don't rewrite the whole file. Suggest the smallest change.

Bad:
> The error handling could be improved and you might want to consider security.

Good:
> **Must fix** `upload.js:31`: `path.join(UPLOAD_DIR, req.body.name)` lets `name = "../../server.js"` write outside the folder. Use `path.basename(name)` and check the result starts with `UPLOAD_DIR`.
>
> **Should fix** `upload.js:48`: `fs.writeFile` errors are caught and ignored, so the user is told the upload worked when the disk is full. Return a 500 instead.
>
> **Consider** `upload.js:12`: `data2` would be clearer as `fileBytes`.

## Checks people often miss
- Off-by-one, `<` vs `<=`, empty collections.
- Equality on floats, dates and time zones.
- Async: missing `await`, unhandled rejections, two requests changing the same thing at once.
- Inputs trusted because "the front end checks it".
- Logging of passwords, tokens or personal data.
- Tests that pass because they don't really assert anything.

## End with a verdict
One line: "Ready to merge", "Merge after the must-fix items", or "Needs another pass", and why.
