import type { MovePlan } from '@/lib/types'

import { describe, expect, it } from 'vitest'

import { makeSession } from '../test/make-session'
import { projectMoveSummary, projectMoveToast, projectToMove } from './project-move'

/**
 * A plan of a move of one file, overridden per case.
 */
function plan(overrides: Partial<MovePlan> = {}): MovePlan {
  return {
    summary: 'Moves 1 file from Work to Personal',
    items: [],
    destinationNewer: false,
    desktop: 'add',
    blockers: [],
    appsToQuit: [],
    notes: [],
    ...overrides,
  }
}

const a = makeSession({ id: 'a', cwd: '/work/app' })
const b = makeSession({ id: 'b', cwd: '/work/app' })
const c = makeSession({ id: 'c', cwd: '/work/app' })

describe('projectToMove', () => {
  const other = makeSession({ id: 'o', cwd: '/work/other' })
  const archived = makeSession({ id: 'x', cwd: '/work/app', archived: true })

  it('offers the folder’s active sessions when there are at least two', () => {
    expect(projectToMove(a, [a, b, other, archived], 1)).toEqual([a, b])
  })

  it('offers nothing for a lone session, a folderless one, an archived one or with nowhere to go', () => {
    expect(projectToMove(other, [a, b, other], 1)).toBeNull()
    expect(
      projectToMove(makeSession({ cwd: null }), [makeSession({ cwd: null }), makeSession({ cwd: null })], 1),
    ).toBeNull()
    expect(projectToMove(archived, [a, b, archived], 1)).toBeNull()
    expect(projectToMove(a, [a, b], 0)).toBeNull()
  })
})

describe('projectMoveSummary', () => {
  it('moves what it can and leaves the rest with why', () => {
    const summary = projectMoveSummary(
      [
        { session: a, plan: plan({ appsToQuit: [{ homeId: 'p1', label: 'Claude (Work)' }] }) },
        { session: b, plan: plan({ blockers: ['Close it in the terminal first'] }) },
        { session: c, failure: 'Transcript deleted' },
      ],
      false,
      'Personal',
    )
    expect(summary.ready).toEqual([a])
    expect(summary.skipped).toEqual([
      { session: b, reason: 'Close it in the terminal first' },
      { session: c, reason: 'Transcript deleted' },
    ])
    expect(summary.appsToQuit).toEqual([{ homeId: 'p1', label: 'Claude (Work)' }])
  })

  it('moves a session with a newer copy at the destination only once the user agrees', () => {
    const planned = [
      { session: a, plan: plan({ destinationNewer: true }) },
      { session: b, plan: plan() },
    ]
    const kept = projectMoveSummary(planned, false, 'Personal')
    expect(kept.ready).toEqual([b])
    expect(kept.skipped).toEqual([{ session: a, reason: 'Personal has a newer copy' }])
    expect(kept.newerCount).toBe(1)
    const replaced = projectMoveSummary(planned, true, 'Personal')
    expect(replaced.ready).toEqual([a, b])
    expect(replaced.newerCount).toBe(1)
  })

  it('names each app to quit once, and none for a session that stays', () => {
    const work = { homeId: 'p1', label: 'Claude (Work)' }
    const personal = { homeId: 'p2', label: 'Claude (Personal)' }
    const summary = projectMoveSummary(
      [
        { session: a, plan: plan({ appsToQuit: [work] }) },
        { session: b, plan: plan({ appsToQuit: [work] }) },
        { session: c, plan: plan({ appsToQuit: [personal], blockers: ['Busy'] }) },
      ],
      false,
      'Personal',
    )
    expect(summary.appsToQuit).toEqual([work])
  })
})

describe('projectMoveToast', () => {
  it('says how many moved, and nothing more when all did', () => {
    expect(projectMoveToast({ moved: 3, failed: [], memoryConflicts: [] }, 0, 'Personal')).toEqual({
      tone: 'success',
      title: 'Moved 3 sessions to Personal',
      description: '',
    })
  })

  it('counts what was left, names each reason once and the memory the destination kept', () => {
    const toast = projectMoveToast(
      {
        moved: 1,
        failed: [
          { session: b, reason: 'Claude (Personal) is still running' },
          { session: c, reason: 'Claude (Personal) is still running' },
        ],
        memoryConflicts: ['deploy.md'],
      },
      1,
      'Personal',
    )
    expect(toast.tone).toBe('success')
    expect(toast.title).toBe('Moved 1 session to Personal')
    expect(toast.description).toBe(
      '1 moved · 3 left here. Claude (Personal) is still running. Personal kept its own memory of deploy.md',
    )
  })

  it('is an error when nothing moved', () => {
    const toast = projectMoveToast(
      { moved: 0, failed: [{ session: a, reason: 'Busy' }], memoryConflicts: [] },
      0,
      'Personal',
    )
    expect(toast).toEqual({
      tone: 'error',
      title: 'No sessions moved to Personal',
      description: '0 moved · 1 left here. Busy',
    })
  })
})
