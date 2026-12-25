// The sections of the Settings page, by the id the page gives each one and the title it shows.
// The search (Ctrl+K) lists them; `#settings?at=<id>` opens Settings at that section.
export const SETTINGS_SECTIONS = [
  { id: 'alerts', title: 'Alerts' },
  { id: 'sounds', title: 'Sounds' },
  { id: 'quiet', title: 'Quiet hours' },
  { id: 'motion', title: 'Look and motion' },
  { id: 'start', title: 'Start with the PC' },
  { id: 'quit', title: 'Quit' },
  { id: 'mini', title: 'Mini mode' },
  // Only on a PC with HeadsetControl: `has` is the field of get_settings_info that says so.
  { id: 'headsets', title: 'Wireless headsets', has: 'headset_tool' },
  { id: 'protected', title: 'Protected folders' },
  { id: 'ignored', title: 'Ignored log messages' },
  { id: 'hidden', title: 'Hidden suggestions' },
  { id: 'log', title: 'Action log' },
];

/** The sections this PC has, by what `get_settings_info` answered (null while it is not known). */
export const sectionsHere = (info) => SETTINGS_SECTIONS.filter((s) => !s.has || !!info?.[s.has]);
