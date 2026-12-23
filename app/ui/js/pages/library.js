import { $, el } from '../dom.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { card, row, toggle } from '../settings/ui.js';
import { resetLine } from '../settings/resetrow.js';
import { buildSkillsTab } from '../settings/skillstab.js';
import { buildPluginsTab } from '../settings/pluginstab.js';

export function startLibrary(settings) {
  const page = $('.page[data-page="library"]');
  const heading = el('h2', 'set-card-title', 'Skills');
  heading.id = 'library-skills-title';
  heading.tabIndex = -1;
  page.append(heading);
  const skills = buildSkillsTab(page, settings);
  const pluginsHeading = el('h2', 'set-card-title', 'Plug-ins');
  pluginsHeading.id = 'library-plugins-title';
  page.append(pluginsHeading);
  const plugins = buildPluginsTab(page, settings);
  card(page, 'Knowledge', 'Coming later. Keep reference material here to use in your chats.');
  card(page, 'Characters', 'Coming later. Give a chat its own instructions and model preferences.');
  settings.onChange(skills.sync);
  return {
    setActive(on) {
      if (on) skills.refresh();
      plugins.setActive(on);
    },
    actions: [
      { id: 'library:skills', label: 'Library: Skills', route: 'library', run: skills.focusSwitch },
      { id: 'library:skill-add', label: 'Library: Add a skill', route: 'library', run: skills.addSkill },
      { id: 'library:plugins', label: 'Library: Plug-ins', route: 'library', run: plugins.focusFirst },
      { id: 'library:plugin-add', label: 'Library: Add a plug-in', route: 'library', run: plugins.add },
    ],
  };
}

const EXPERIMENTS = [
  ['labArena', 'Arena', 'Compare two answers to the same prompt.'],
  ['labBench', 'Bench', 'Run evaluations and compare model results.'],
  ['labWorkflows', 'Workflows', 'Connect steps for a job you run more than once.'],
];

export function startLabs(settings) {
  const page = $('.page[data-page="labs"]');
  page.append(el('h2', 'set-card-title', 'Experimental features'));
  const preview = card(page, 'Coming later');
  const visibility = card(page, 'Show in Labs', 'Choose which features appear above.');
  for (const [key, title, description] of EXPERIMENTS) {
    const feature = row(preview, title, description);
    const preference = row(visibility, title);
    let saving = false;
    const save = async (value) => {
      saving = true;
      sync(settings.current);
      try {
        await settings.save({ interface: { [key]: value } });
      } catch (err) {
        toast(errorText(err), { kind: 'error' });
      } finally {
        saving = false;
        sync(settings.current);
      }
    };
    const control = toggle('Show ' + title, save);
    const reset = resetLine(title, 'Shown', () => save(true));
    preference.text.append(reset.el);
    preference.control.append(control.el);
    function sync(current) {
      const shown = current?.interface?.[key] !== false;
      feature.row.hidden = !shown;
      preview.hidden = [...preview.querySelectorAll('.set-row')].every((item) => item.hidden);
      control.input.checked = shown;
      control.input.disabled = !current || saving;
      reset.sync(shown);
    }
    settings.onChange(sync);
    sync(settings.current);
  }
}
