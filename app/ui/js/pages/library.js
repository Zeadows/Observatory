import { $, el } from '../dom.js';
import { toast } from '../chat/dialog.js';
import { errorText } from '../chat/chatfmt.js';
import { button, card, row, toggle } from '../settings/ui.js';
import { resetLine } from '../settings/resetrow.js';
import { buildSkillsTab } from '../settings/skillstab.js';
import { buildPluginsTab } from '../settings/pluginstab.js';
import { buildKnowledgeTab } from '../settings/knowledgetab.js';
import { buildMemoryTab } from '../settings/memorytab.js';

export function startLibrary(settings, { pulls = null } = {}) {
  const page = $('.page[data-page="library"]');
  const title = (name, id) => {
    const heading = el('h2', 'set-card-title', name);
    heading.id = id;
    heading.tabIndex = -1;
    page.append(heading);
    return heading;
  };
  title('Skills', 'library-skills-title');
  const skills = buildSkillsTab(page, settings);
  title('Plug-ins', 'library-plugins-title');
  const plugins = buildPluginsTab(page, settings);
  const knowledgeTitle = title('Knowledge', 'library-knowledge-title');
  const knowledge = buildKnowledgeTab(page, settings, { pulls });
  const memoryTitle = title('Memory', 'library-memory-title');
  const memory = buildMemoryTab(page, settings);
  title('Characters', 'library-characters-title');
  card(page, null, 'Coming later. Give a chat its own instructions and model preferences.');
  settings.onChange(skills.sync);
  settings.onChange(knowledge.sync);
  settings.onChange(memory.sync);
  const showKnowledge = () => {
    knowledgeTitle.scrollIntoView({ block: 'start' });
    knowledge.focus();
  };
  const showMemory = () => {
    memoryTitle.scrollIntoView({ block: 'start' });
    memory.focus();
  };
  return {
    showKnowledge,
    setActive(on) {
      plugins.setActive(on);
      if (!on) return;
      skills.refresh();
      knowledge.refresh();
      memory.refresh();
    },
    actions: [
      { id: 'library:skills', label: 'Library: Skills', route: 'library', run: skills.focusSwitch },
      { id: 'library:skill-add', label: 'Library: Add a skill', route: 'library', run: skills.addSkill },
      { id: 'library:plugins', label: 'Library: Plug-ins', route: 'library', run: plugins.focusFirst },
      { id: 'library:plugin-add', label: 'Library: Add a plug-in', route: 'library', run: plugins.add },
      { id: 'library:knowledge', label: 'Library: Knowledge', hint: 'Collections of files your chats may search', route: 'library', run: showKnowledge },
      { id: 'library:knowledge-add', label: 'Library: New knowledge collection', route: 'library', run: knowledge.create },
      { id: 'library:memory', label: 'Library: Memory', hint: 'Notes your chats are given when they fit', route: 'library', run: showMemory },
      { id: 'library:memory-add', label: 'Library: New memory note', route: 'library', run: memory.create },
    ],
  };
}

const EXPERIMENTS = [
  ['labWorkflows', 'Workflows', 'Build a job from boxes and wires, and run it as often as you like.', 'openWorkflows'],
  ['labArena', 'Arena', 'Compare two answers to the same prompt.'],
  ['labBench', 'Bench', 'Run evaluations and compare model results.'],
];

/** `open` holds what opens each feature that is there: { openWorkflows }. */
export function startLabs(settings, open = {}) {
  const page = $('.page[data-page="labs"]');
  page.append(el('h2', 'set-card-title', 'Experimental features'));
  const ready = card(page, 'Ready to try', 'These work, and may still change.');
  const preview = card(page, 'Coming later');
  const visibility = card(page, 'Show in Labs', 'Choose which features appear above.');
  for (const [key, title, description, opens] of EXPERIMENTS) {
    const place = opens ? ready : preview;
    const feature = row(place, title, description);
    if (opens) {
      const go = button('Open', 'btn');
      go.setAttribute('aria-label', `Open ${title}`);
      go.addEventListener('click', () => open[opens]?.());
      feature.control.append(go);
    }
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
      place.hidden = [...place.querySelectorAll('.set-row')].every((item) => item.hidden);
      control.input.checked = shown;
      control.input.disabled = !current || saving;
      reset.sync(shown);
    }
    settings.onChange(sync);
    sync(settings.current);
  }
}
