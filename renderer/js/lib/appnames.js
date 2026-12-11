// The app names the Apps page last read, kept for the search (Ctrl+K). Nothing here reads the
// list: until the Apps page has been opened, the search simply has no apps to offer.
let names = null;

export function rememberApps(list) {
  names = Array.isArray(list) ? list.map(String) : null;
}

/** The names, or null when the Apps page has not read the list yet. */
export const knownApps = () => names;

// The games the Games page last read ({ key, name }), for the same search.
let games = null;

export function rememberGames(list) {
  games = Array.isArray(list) ? list.filter((g) => g && g.key && g.name).map((g) => ({ key: String(g.key), name: String(g.name) })) : null;
}

export const knownGames = () => games;
