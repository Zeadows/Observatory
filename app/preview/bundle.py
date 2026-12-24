# Preview bundler: app/ui -> one self-contained HTML file with a mock Tauri bridge, so screens
# can be checked in an HTML previewer without opening the app window.
#
# Usage: python -I app/preview/bundle.py app/ui app/preview/mock.js <out.html> <mode> [route]
#   mode:  live | empty | nogpu   (see mock.js)
#   route: page id such as "roadmap" (no "#/": Git Bash rewrites it as a path)
#
# Each ES module runs in its own function scope; exports go through a shared object M, so add
# new modules to ORDER in dependency order. CSS `vh` units become px because the previewer
# rejects them. Not part of the app: nothing here is bundled into the exe.
import base64, glob, json, os, re, sys
ui, mock, out, mode = sys.argv[1:5]
route = sys.argv[5] if len(sys.argv) > 5 else ('library' if 'sskills' in mode.split('+') else '')
ORDER = ['js/diag.js', 'js/platform.js', 'js/dom.js', 'js/popover.js', 'js/fitdot.js', 'js/errorfmt.js', 'js/errorview.js', 'js/announce.js', 'js/announcefmt.js', 'js/startup.js', 'js/format.js', 'js/chartmath.js', 'js/chart.js', 'js/areas.js', 'js/appearance.js', 'js/icons.js', 'js/pages/roadmap.js',
         'js/sidebar.js', 'js/leaveguard.js', 'js/shell.js', 'js/pages/monitor.js',
         'js/chat/markdown.js', 'js/chat/codefmt.js', 'js/chat/richtext.js', 'js/chat/chatfmt.js', 'js/chat/modelpick.js', 'js/genspeed.js', 'js/chat/context.js', 'js/settings/prefs.js', 'js/settings/store.js', 'js/settings/interfacefmt.js', 'js/settings/interface.js', 'js/settings/appearancefmt.js', 'js/settings/appearanceapply.js', 'js/shortcuts.js', 'js/chat/api.js', 'js/chat/render.js',
         'js/chat/dialog.js', 'js/chat/historychoice.js', 'js/chat/historynote.js', 'js/chat/pluginfmt.js', 'js/chat/toolfmt.js', 'js/chat/permfmt.js', 'js/chat/difffmt.js', 'js/chat/diffview.js', 'js/chat/commandsteps.js', 'js/chat/memoryfmt.js', 'js/chat/memorycard.js', 'js/chat/askfmt.js', 'js/chat/askstate.js', 'js/chat/knowledgefmt.js', 'js/chat/verifyfmt.js', 'js/chat/timelinefmt.js', 'js/chat/stream.js', 'js/chat/askbar.js', 'js/chat/askcard.js', 'js/chat/sentfmt.js', 'js/chat/toolchips.js', 'js/chat/knowledgeused.js', 'js/chat/memoryused.js', 'js/chat/sentview.js',
         'js/chat/estimatefmt.js', 'js/chat/compactfmt.js', 'js/chat/msgwindow.js', 'js/chat/versionfmt.js', 'js/chat/replayfmt.js', 'js/chat/view.js', 'js/chat/attachfmt.js', 'js/chat/pdftext.js', 'js/chat/attachments.js', 'js/chat/permpicker.js', 'js/chat/pluginpicker.js', 'js/chat/devbar.js',
         'js/chat/preview-allowlist.js', 'js/chat/preview-sanitize.js', 'js/chat/preview.js', 'js/chat/sidefmt.js', 'js/chat/side.js', 'js/chat/branchfmt.js', 'js/chat/branchpanel.js',
         'js/chat/findfmt.js', 'js/chat/find.js', 'js/chat/exportfmt.js', 'js/settings/paths.js', 'js/chat/exportdialog.js', 'js/chat/fit.js', 'js/chat/fitpicker.js',
         'js/settings/datafmt.js', 'js/settings/ui.js', 'js/settings/noteform.js', 'js/settings/usage.js', 'js/settings/migrate.js',
         'js/chat/virtualfmt.js', 'js/chat/list.js', 'js/chat/models.js', 'js/chat/meter.js', 'js/chat/emptystate.js', 'js/chat/turns.js', 'js/chat/compact.js',
         'js/chat/composer.js', 'js/chat/knowledgechip.js', 'js/chat/replyactions.js', 'js/chat/commands.js',
         'js/pages/chat.js', 'js/settings/skillstab.js', 'js/settings/pluginstab.js', 'js/settings/commandcard.js', 'js/settings/devtab.js',
         'js/settings/knowledgetab.js', 'js/settings/resetrow.js', 'js/settings/serverfmt.js', 'js/settings/servercard.js', 'js/settings/memorytab.js', 'js/pages/library.js', 'js/settings/uitab.js', 'js/settings/appearancetab.js', 'js/settings/profilestab.js', 'js/editmodefmt.js', 'js/editmode.js', 'js/settings/askcard.js', 'js/settings/editcard.js', 'js/settings/permrules.js', 'js/settings/chatdata.js', 'js/settings/datahealthfmt.js', 'js/settings/datahealth.js',
         'js/settings/backupfmt.js', 'js/settings/backup.js', 'js/settings/trash.js', 'js/settings/recoveryfmt.js', 'js/settings/recovery.js', 'js/settings/searchfmt.js', 'js/settings/search.js',
         'js/setup/links.js', 'js/setup/catalog.js', 'js/setup/modelref.js', 'js/setup/setupfmt.js', 'js/setup/pulls.js', 'js/localai.js', 'js/pages/loadedfmt.js', 'js/statuschipfmt.js', 'js/statuschip.js', 'js/gamemodefmt.js', 'js/titlebar.js', 'js/appmenu.js', 'js/setup/tour.js', 'js/updatesfmt.js', 'js/setup/wizard.js', 'js/setup/notices.js', 'js/settings/localaicard.js',
         'js/updates.js', 'js/settings/updatescard.js', 'js/settings/quicktrayfmt.js', 'js/settings/quickaskcard.js', 'js/settings/traycard.js', 'js/quicktray.js',
         'js/settings/genfactsfmt.js', 'js/settings/genfacts.js', 'js/settings/toolprofilefmt.js', 'js/settings/toolprofile.js', 'js/settings/effortcard.js', 'js/pages/settings.js',
         'js/pages/loadedsource.js', 'js/pages/loadedcard.js', 'js/pages/eventsfmt.js', 'js/pages/eventscard.js',
         'js/pages/modelslibraryfmt.js', 'js/pages/modelsdiscover.js', 'js/pages/pcfit.js', 'js/pages/models.js',
         'js/workflows/wfdoc.js', 'js/workflows/wfhistory.js', 'js/workflows/wfsearch.js', 'js/workflows/wfkeys.js', 'js/workflows/wfrun.js', 'js/workflows/wftext.js', 'js/workflows/wftheme.js', 'js/workflows/wffield.js', 'js/workflows/wfgraph.js', 'js/workflows/wfsources.js', 'js/workflows/wfinline.js', 'js/workflows/wfminimap.js', 'js/workflows/wfeditor.js', 'js/workflows/wfpanel.js', 'js/workflows/wfdialogs.js', 'js/workflows/wfhome.js', 'js/pages/workflows.js',
         'js/monitorstripfmt.js', 'js/monitorstrip.js', 'js/monitorwindow.js', 'js/look.js', 'js/popout.js', 'js/quickaskfmt.js', 'js/quickask.js',
         'js/selftest-preview.js', 'js/selftest-context.js', 'js/selftest-history.js', 'js/selftest-setup.js', 'js/selftest-richtext.js', 'js/selftest.js', 'js/main.js']
# S18a: '+quick' renders the quick ask box (quick.html, js/quickmain.js) instead of the main window.
quick = 'quick' in mode.split('+')
if quick:
    ORDER[-1] = 'js/quickmain.js'
h = open(f'{ui}/{"quick" if quick else "index"}.html', encoding='utf-8').read()
h = re.sub(r'<link rel="stylesheet" href="([^"]+)">',
           lambda m: '<style>' + open(f'{ui}/{m.group(1)}', encoding='utf-8').read().replace('100vh', '820px') + '</style>', h)
parts = []
for f in ORDER:
    s = open(f'{ui}/{f}', encoding='utf-8-sig').read()  # a byte-order mark would hide an import
    s = re.sub(r'^import\s+[\'"][^\'"]+[\'"];.*$', '', s, flags=re.M)  # side-effect imports
    s = re.sub(r'^import\s*\{([\s\S]*?)\}\s*from\s*[\'"][^\'"]+[\'"];', lambda m: 'const {' + m.group(1) + '} = M;', s, flags=re.M)
    names = re.findall(r'^export\s+(?:async\s+)?(?:function|const|let|class)\s+([A-Za-z_$][\w$]*)', s, flags=re.M)
    s = re.sub(r'^export\s+', '', s, flags=re.M)
    s = s.replace('show(parseRoute(location.hash, showLabs));', 'show(parseRoute(window.__MOCK_HASH__ ?? location.hash, showLabs));')
    s = s.replace('isMonitorWindow(search = location.search)', 'isMonitorWindow(search = window.__MOCK_SEARCH__ ?? location.search)')  # S10: +popout
    # pdf.js cannot run in the preview: mock.js stands in for the module and its worker, and the
    # page's own extraction code (page loop, limits, progress) runs against it.
    s = s.replace('import(PDFJS_SRC)', 'Promise.resolve(window.__MOCK_PDFJS__)')
    s = s.replace("new Worker(WORKER_SRC, { type: 'module' })", 'window.__MOCK_PDFJS__.worker()')
    # S11: Prism's worker cannot start from a file; the preview tokenises on the page instead.
    s = s.replace('new Worker(PRISM_WORKER)', 'window.__PREVIEW_PRISM_WORKER__()')
    # S17: the workflow canvas's library is a module too; here it runs in its own function below.
    s = s.replace('import(LITEGRAPH_SRC)', 'Promise.resolve(window.__PREVIEW_LITEGRAPH__())')
    parts.append(f'// {f}\n(() => {{\n{s}\nObject.assign(M, {{ {", ".join(names)} }});\n}})();')
js = 'const M = {};\n' + '\n'.join(parts)
h = re.sub(r'<script type="module" src="js/(?:main|quickmain)\.js"></script>', '', h)
# S11: KaTeX and Prism load from the app's files at run time; here they are inlined up front
# (KaTeX's fonts as data: addresses), so the page finds them already there.
def vendored():
    css = open(f'{ui}/vendor/katex/katex.min.css', encoding='utf-8').read()
    def font(m):
        data = base64.b64encode(open(f'{ui}/vendor/katex/{m.group(1)}', 'rb').read()).decode()
        return f'url(data:font/woff2;base64,{data})'
    css = re.sub(r'url\((fonts/[A-Za-z0-9_-]+\.woff2)\)', font, css)
    out = f'<style data-katex>{css}</style>'
    out += f'<script>{safe(open(f"{ui}/vendor/katex/katex.min.js", encoding="utf-8").read())}</script>'
    files = re.search(r'PRISM_FILES = \[([^\]]*)\]', open(f'{ui}/js/chat/codefmt.js', encoding='utf-8').read()).group(1)
    out += '<script>window.Prism={manual:true,disableWorkerMessageHandler:true};</script>'
    for name in re.findall(r"'([a-z-]+)'", files):
        out += f'<script>{safe(open(f"{ui}/vendor/prism/prism-{name}.min.js", encoding="utf-8").read())}</script>'
    out += ('<script>window.__PREVIEW_PRISM_WORKER__=()=>{const w={terminate(){},postMessage(d){setTimeout(()=>'
            'w.onmessage?.({data:{tokens:Prism.tokenize(d.text,Prism.languages[d.lang])}}))}};'
            'setTimeout(()=>w.onmessage?.({data:{ready:true}}));return w};</script>')
    graph = open(f'{ui}/vendor/litegraph/litegraph.es.js', encoding='utf-8').read()
    def exports(m):
        pairs = [p.split(' as ') for p in (x.strip() for x in m.group(1).split(',')) if p]
        return 'return {' + ', '.join(f'{p[-1].strip()}: {p[0].strip()}' for p in pairs) + '};'
    graph = re.sub(r'^export \{([\s\S]*?)\};', exports, graph, flags=re.M)
    graph = re.sub(r'^//# sourceMappingURL.*$', '', graph, flags=re.M)
    out += f'<script>window.__PREVIEW_LITEGRAPH__=()=>{{{safe(graph)}\n}};</script>'
    # S17: the mock's boxes and starters are the core's own.
    templates = {}
    for path in sorted(glob.glob(f'{ui}/../src-tauri/src/workflows/templates/*.json')):
        templates[os.path.basename(path)[:-5]] = json.load(open(path, encoding='utf-8'))
    catalogue = json.load(open(f'{ui}/tests/fixtures/workflow-catalogue.json', encoding='utf-8'))
    out += f'<script>window.__MOCK_WORKFLOWS__={safe(json.dumps({"catalogue": catalogue, "templates": templates}))};</script>'
    return out
pre = f'<script>window.__MOCK_MODE__={mode!r};' + (f'window.__MOCK_HASH__={route!r};' if route else '') + '</script>'
# A "</script" inside a string (sample pages, the self-test's corpus) would end the inline script.
def safe(code):
    return re.sub(r"</(script)", lambda m: r"<\/" + m.group(1), code, flags=re.I)
h = h.replace('</body>', vendored() + pre + f'<script>{safe(open(mock, encoding="utf-8").read())}</script><script>{safe(js)}</script></body>')
h = re.sub(r'(\d+(?:\.\d+)?)vh', lambda m: f'{round(float(m.group(1)) * 8.2)}px', h)  # preview tool rejects vh
open(out, 'w', encoding='utf-8').write(h)
