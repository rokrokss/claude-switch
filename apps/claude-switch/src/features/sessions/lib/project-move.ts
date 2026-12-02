import type { AppToQuit, MovePlan, Session } from '@/lib/types'

import { distinctReasons } from './distinct-reasons'
import { sessionCount } from './session-count'

/**
 * What planning one of a project's sessions found: the plan, or why there is
 * none.
 */
export type PlannedSessionMove =
  | {
      /**
       * The session planned.
       */
      session: Session
      /**
       * What moving it would do.
       */
      plan: MovePlan
    }
  | {
      /**
       * The session that couldn't be planned.
       */
      session: Session
      /**
       * Why it can't move.
       */
      failure: string
    }

/**
 * A session a project move leaves where it is, and why.
 */
export type SkippedMove = {
  /**
   * The session left behind.
   */
  session: Session
  /**
   * Why it stays.
   */
  reason: string
}

/**
 * What a project move would do, as its dialog shows it.
 */
export type ProjectMoveSummary = {
  /**
   * The sessions that move, in the order they were planned.
   */
  ready: Array<Session>
  /**
   * The sessions left where they are, and why.
   */
  skipped: Array<SkippedMove>
  /**
   * How many of the sessions have a newer copy at the destination, which
   * only move once the user agrees to replace it.
   */
  newerCount: number
  /**
   * The desktop apps that have to quit before the ready sessions move, each
   * once.
   */
  appsToQuit: Array<AppToQuit>
}

/**
 * What a project move did.
 */
export type ProjectMoveResult = {
  /**
   * How many sessions moved.
   */
  moved: number
  /**
   * The sessions whose move failed, and why.
   */
  failed: Array<SkippedMove>
  /**
   * The memory files both profiles have, differently; the destination's were
   * kept. Each once.
   */
  memoryConflicts: Array<string>
}

/**
 * The toast that tells the user what a project move did.
 */
type ProjectMoveToast = {
  /**
   * A success when any session moved, else an error.
   */
  tone: 'success' | 'error'
  /**
   * Its title.
   */
  title: string
  /**
   * What was left behind and why, and the memory the destination kept.
   */
  description: string
}

/**
 * The active sessions of `sessions` that work in folder `cwd`: the project a
 * project move moves.
 */
function projectSessions(sessions: ReadonlyArray<Session>, cwd: string): Array<Session> {
  return sessions.filter((session) => !session.archived && session.cwd === cwd)
}

/**
 * The project `session`'s row offers to move, out of the profile's
 * `sessions`, with `targetCount` other profiles of its app to move to: its
 * folder's active sessions, when there are at least two of them and
 * somewhere to go. `null` when the row offers no project move.
 */
export function projectToMove(
  session: Session,
  sessions: ReadonlyArray<Session>,
  targetCount: number,
): Array<Session> | null {
  if (session.archived || session.cwd === null || targetCount === 0) {
    return null
  }
  const project = projectSessions(sessions, session.cwd)
  return project.length < 2 ? null : project
}

/**
 * What moving the sessions of `planned` to `destinationLabel` would do, the
 * user having agreed to replace newer copies there if `replaceNewer`: a
 * session moves unless it couldn't be planned, its plan is blocked, or the
 * destination has a newer copy the user didn't agree to replace.
 */
export function projectMoveSummary(
  planned: ReadonlyArray<PlannedSessionMove>,
  replaceNewer: boolean,
  destinationLabel: string,
): ProjectMoveSummary {
  const ready: Array<Session> = []
  const skipped: Array<SkippedMove> = []
  const appsToQuit = new Map<string, AppToQuit>()
  let newerCount = 0
  for (const item of planned) {
    if ('failure' in item) {
      skipped.push({ session: item.session, reason: item.failure })
      continue
    }
    const { session, plan } = item
    if (plan.blockers.length > 0) {
      skipped.push({ session, reason: plan.blockers.join('. ') })
      continue
    }
    if (plan.destinationNewer) {
      newerCount += 1
      if (!replaceNewer) {
        skipped.push({ session, reason: `${destinationLabel} has a newer copy` })
        continue
      }
    }
    ready.push(session)
    for (const app of plan.appsToQuit) {
      appsToQuit.set(app.homeId, app)
    }
  }
  return { ready, skipped, newerCount, appsToQuit: [...appsToQuit.values()] }
}

/**
 * What the toast after moving a project to `destinationLabel` says of
 * `result`, `skippedCount` sessions having been left out before it started:
 * how many moved and were left behind, each distinct reason a move failed
 * once, the first few of them with a count of the rest, and the memory the
 * destination kept its own of.
 */
export function projectMoveToast(
  result: ProjectMoveResult,
  skippedCount: number,
  destinationLabel: string,
): ProjectMoveToast {
  const parts: Array<string> = []
  const leftBehind = skippedCount + result.failed.length
  if (leftBehind > 0) {
    parts.push(`${result.moved} moved · ${leftBehind} left here`)
  }
  const reasons = distinctReasons(result.failed.map((failed) => failed.reason))
  if (reasons !== null) {
    parts.push(reasons)
  }
  if (result.memoryConflicts.length > 0) {
    parts.push(`${destinationLabel} kept its own memory of ${result.memoryConflicts.join(', ')}`)
  }
  const description = parts.join('. ')
  if (result.moved > 0) {
    return { tone: 'success', title: `Moved ${sessionCount(result.moved)} to ${destinationLabel}`, description }
  }
  return { tone: 'error', title: `No sessions moved to ${destinationLabel}`, description }
}
