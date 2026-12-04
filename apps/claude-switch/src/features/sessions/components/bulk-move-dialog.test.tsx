import type { MovePlan, Session } from '@/lib/types'

import { screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { beforeEach, describe, expect, it, vi } from 'vitest'

import { ToastProvider } from '@/design'
import { moveSession, planSessionMoves } from '@/lib/commands'
import { queryKeys } from '@/lib/query/keys'
import { renderWithQuery } from '@/test/render-with-query'

import { makeSession } from '../test/make-session'
import { BulkMoveDialog } from './bulk-move-dialog'

vi.mock('@/lib/commands', () => ({
  moveSession: vi.fn(),
  planSessionMoves: vi.fn(),
}))

/**
 * The project's three sessions.
 */
const project: Array<Session> = [
  makeSession({ id: 'a', title: 'Fix the login bug', cwd: '/Users/me/app' }),
  makeSession({ id: 'b', title: 'Plan the launch', cwd: '/Users/me/app' }),
  makeSession({ id: 'c', title: 'Gone', cwd: '/Users/me/app', unmovableReason: 'Transcript deleted' }),
]

/**
 * Makes each session's plan a move of one file, overridden for the sessions
 * in `overrides`.
 */
function mockPlans(overrides: Record<string, Partial<MovePlan>> = {}) {
  vi.mocked(planSessionMoves).mockImplementation(async (_profileId, sessionIds) =>
    sessionIds.map((sessionId) => ({
      sessionId,
      plan: {
        summary: 'Moves 1 file from Work to Personal',
        items: [],
        destinationNewer: false,
        desktop: 'add',
        blockers: [],
        appsToQuit: [],
        notes: [],
        ...overrides[sessionId],
      },
      failure: null,
    })),
  )
}

/**
 * Renders the dialog moving the project to Personal.
 */
function renderDialog() {
  const onClose = vi.fn()
  const user = userEvent.setup()
  const result = renderWithQuery(
    <ToastProvider>
      <BulkMoveDialog
        profileId="work"
        title="Move 3 sessions in ~/app to Personal?"
        sessions={project}
        destination={{ id: 'personal', label: 'Personal' }}
        onClose={onClose}
      />
    </ToastProvider>,
  )
  return { ...result, onClose, user }
}

beforeEach(() => {
  vi.mocked(planSessionMoves).mockReset()
  vi.mocked(moveSession).mockReset().mockResolvedValue({ memoryConflicts: [] })
})

describe('BulkMoveDialog', () => {
  it('moves every session that can, one at a time, and leaves the rest', async () => {
    mockPlans()
    const { user, onClose, client } = renderDialog()
    expect(screen.getByRole('dialog', { name: 'Move 3 sessions in ~/app to Personal?' })).toBeInTheDocument()
    const invalidate = vi.spyOn(client, 'invalidateQueries')
    expect(await screen.findByText('2 sessions move to Personal, 1 stay here.')).toBeInTheDocument()
    expect(screen.getByText('Transcript deleted')).toBeInTheDocument()
    expect(planSessionMoves).toHaveBeenCalledOnce()
    expect(planSessionMoves).toHaveBeenCalledWith('work', ['a', 'b'], 'personal')
    await user.click(screen.getByRole('button', { name: /^Move 2/ }))
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce())
    expect(vi.mocked(moveSession).mock.calls).toEqual([
      ['work', 'a', 'personal', false, false],
      ['work', 'b', 'personal', false, false],
    ])
    expect(invalidate).toHaveBeenCalledTimes(1)
    expect(invalidate).toHaveBeenCalledWith({ queryKey: queryKeys.sessions.all })
    expect((await screen.findAllByText('Moved 2 sessions to Personal')).length).toBeGreaterThan(0)
  })

  it('moves a session with a newer copy at the destination only once the user agrees', async () => {
    mockPlans({ a: { destinationNewer: true } })
    const { user } = renderDialog()
    await user.click(await screen.findByRole('checkbox', { name: /Replace newer copies/ }))
    await user.click(screen.getByRole('button', { name: /^Move 2/ }))
    await waitFor(() => expect(moveSession).toHaveBeenCalledTimes(2))
    expect(moveSession).toHaveBeenCalledWith('work', 'a', 'personal', true, false)
  })

  it('leaves a session with a newer copy at the destination unless the user agrees', async () => {
    mockPlans({ a: { destinationNewer: true } })
    const { user } = renderDialog()
    await user.click(await screen.findByRole('button', { name: /^Move 1/ }))
    await waitFor(() => expect(moveSession).toHaveBeenCalledOnce())
    expect(moveSession).toHaveBeenCalledWith('work', 'b', 'personal', false, false)
  })

  it('names the desktop app in the way once on the button and quits it', async () => {
    const app = { homeId: 'personal', label: 'Claude (Personal)' }
    mockPlans({ a: { appsToQuit: [app] }, b: { appsToQuit: [app] } })
    const { user } = renderDialog()
    await user.click(await screen.findByRole('button', { name: 'Quit Claude (Personal) and move 2' }))
    await waitFor(() => expect(moveSession).toHaveBeenCalledTimes(2))
    expect(moveSession).toHaveBeenCalledWith('work', 'a', 'personal', false, true)
  })

  it('goes on past a move that fails, and says so', async () => {
    mockPlans()
    vi.mocked(moveSession).mockRejectedValueOnce({ kind: 'Validation', message: 'Claude (Personal) is still running' })
    const { user, onClose } = renderDialog()
    await user.click(await screen.findByRole('button', { name: /^Move 2/ }))
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce())
    expect(moveSession).toHaveBeenCalledTimes(2)
    expect((await screen.findAllByText('Moved 1 session to Personal')).length).toBeGreaterThan(0)
    expect(screen.getAllByText(/Claude \(Personal\) is still running/).length).toBeGreaterThan(0)
  })

  it('can’t be closed while the sessions are moving', async () => {
    mockPlans()
    let finishFirst: (value: { memoryConflicts: Array<string> }) => void = () => {}
    vi.mocked(moveSession).mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finishFirst = resolve
        }),
    )
    const { user, onClose } = renderDialog()
    await user.click(await screen.findByRole('button', { name: /^Move 2/ }))
    expect(await screen.findByRole('button', { name: 'Moving 1 of 2…' })).toBeDisabled()
    expect(screen.getByRole('button', { name: /Cancel/ })).toBeDisabled()
    await user.keyboard('{Escape}')
    expect(onClose).not.toHaveBeenCalled()
    finishFirst({ memoryConflicts: [] })
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce())
    expect(moveSession).toHaveBeenCalledTimes(2)
  })

  it('leaves a session whose plan failed, and says why', async () => {
    vi.mocked(planSessionMoves).mockResolvedValue([
      { sessionId: 'a', plan: null, failure: 'session a not found in Work' },
      { sessionId: 'b', plan: null, failure: 'session b not found in Work' },
    ])
    renderDialog()
    expect(await screen.findByText('None of these sessions can move right now.')).toBeInTheDocument()
    expect(screen.getByText('session a not found in Work')).toBeInTheDocument()
  })

  it('offers no way to go ahead when nothing can move', async () => {
    mockPlans({
      a: { blockers: ['Close it in the terminal first'] },
      b: { blockers: ['Close it in the terminal first'] },
    })
    renderDialog()
    expect(await screen.findByText('None of these sessions can move right now.')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: /^Move 0/ })).toBeDisabled()
  })
})
