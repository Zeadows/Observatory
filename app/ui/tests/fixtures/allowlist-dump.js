// The preview allowlist as plain data, for app/ui/tests/fixtures/preview-allowlist.json.
// The Node test (preview.test.js) and the Rust test (preview_check_tests.rs) both compare their
// own copy of the lists with that file, so the page and the core can never drift apart.
// Regenerate after a deliberate change:
//   node app/ui/tests/fixtures/allowlist-dump.js > app/ui/tests/fixtures/preview-allowlist.json
import { HTML_ELEMENTS, HTML_VOID, SVG_ELEMENTS, STRUCTURE, GLOBAL_ATTRS } from '../../js/chat/preview-allowlist.js';

export function allowlistData() {
  const sorted = (o) => Object.fromEntries(Object.keys(o).sort().map((k) => [k, [...o[k]].sort()]));
  return {
    structure: [...STRUCTURE].sort(),
    htmlVoid: [...HTML_VOID].sort(),
    globalAttrs: [...GLOBAL_ATTRS].sort(),
    htmlElements: sorted(HTML_ELEMENTS),
    svgElements: sorted(SVG_ELEMENTS),
  };
}

if (process.argv[1] && import.meta.url.endsWith(process.argv[1].replace(/\\/g, '/').split('/').pop())) {
  process.stdout.write(`${JSON.stringify(allowlistData(), null, 2)}\n`);
}
