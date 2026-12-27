/** What stands over a player in the world: its name as its team writes it, the score below it, and who may see them. */
import { PLAIN, type Run } from './components.js';
import type { View } from './gui.js';
import { scoreRuns } from './panels/sidebar.js';
import { shownName } from './panels/players.js';
import type { PanelState } from './state.js';

type Source = Pick<View, 'state' | 'fonts'>;

/** The name over a player. (the name the server gives it in the player list is not used here) */
export function tagName(v: Source, name: string): Run[] { return shownName(v, name, undefined); }

/** The line below the name, null: the server shows none. The game draws it up to 10 blocks away; without a score it is 0. */
export function tagScore(v: Source, name: string): Run[] | null {
  const { below, belowTitle } = v.state.scores ?? {};
  if (!below) return null;
  const score = scoreRuns(v, Object.hasOwn(below, name) ? below[name] : 0, PLAIN);
  return [...score, { text: ' ', style: PLAIN }, ...v.fonts.runs(belowTitle, PLAIN, 256)];
}

/**
 * Whether the bot sees the name of `owner` (a player's name, another entity's UUID): teams can hide it. `hidden`: the
 * entity is invisible to the bot.
 */
export function tagVisible(state: PanelState, owner: string, bot: string, hidden = false): boolean {
  const theirs = state.teamOf(owner), mine = state.teamOf(bot), teams = state.teams?.teams;
  const team = theirs !== undefined && teams && Object.hasOwn(teams, theirs) ? teams[theirs] : undefined;
  if (!team) return !hidden;
  switch (team.nametag) {
    case 'never': return false;
    case 'hideForOtherTeams': return mine === undefined ? !hidden : mine === theirs && (!!team.seeInvisible || !hidden);
    case 'hideForOwnTeam': return !hidden && (mine === undefined || mine !== theirs);
    default: return !hidden;
  }
}
