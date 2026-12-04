import type { AppToQuit, Session } from '@/lib/types'
import type { ProjectMoveSummary } from '../lib/project-move'
import type { MoveTarget } from './move-session-dialog'

import { useState } from 'react'

import { Button, Dialog, Kbd, useToast } from '@/design'

import { useBulkMove, useBulkMovePlans } from '../api/use-session-actions'
import { projectMoveSummary, projectMoveToast } from '../lib/project-move'
import { sessionCount } from '../lib/session-count'
import { PrimaryAction } from './confirm-session-action-dialog'
import { FailureNotice } from './failure-notice'
import { untitledSessionLabel } from './session-row'

type Props = {
  /**
   * The profile the sessions are in — a managed profile's id, or
   * `default:<app>`.
   */
  profileId: string
  /**
   * The question the dialog asks, naming what moves where.
   */
  title: string
  /**
   * The sessions to move: a project's, or all the profile's active ones.
   */
  sessions: Array<Session>
  /**
   * Where to move them.
   */
  destination: MoveTarget
  /**
   * Closes the dialog: once the move is done, or when it is called off.
   */
  onClose: () => void
}

type SummaryDetailsProps = {
  /**
   * What the move would do.
   */
  summary: ProjectMoveSummary
  /**
   * Whether the user agreed to replace newer copies at the destination.
   */
  replaceNewer: boolean
  /**
   * Where the sessions go.
   */
  destinationLabel: string
  /**
   * Records the user's answer to replacing newer copies.
   */
  onReplaceNewerChange: (replaceNewer: boolean) => void
}

/**
 * Moves many of a profile's sessions to another profile — a project's, the
 * sessions working in one folder, or all its active ones — after showing what
 * would happen: how many move, which stay and why, and the apps that quit
 * first. Newer copies at the
 * destination are only replaced once the user ticks the box; until then
 * those sessions stay. The sessions move one at a time, and one that fails
 * doesn't stop the rest; the dialog counts them off and can't be closed until
 * they're done, then a toast says what moved and what didn't.
 */
export function BulkMoveDialog({ profileId, title, sessions, destination, onClose }: Props) {
  const move = useBulkMove(profileId)
  const plansQuery = useBulkMovePlans(profileId, sessions, destination.id, move.isPending)
  const toast = useToast()
  const [replaceNewer, setReplaceNewer] = useState(false)
  const [done, setDone] = useState(0)

  const summary =
    plansQuery.data === undefined ? undefined : projectMoveSummary(plansQuery.data, replaceNewer, destination.label)
  const ready = summary?.ready ?? []
  const appsToQuit = summary?.appsToQuit ?? []
  const canConfirm = ready.length > 0 && !move.isPending

  function handleConfirm() {
    if (summary === undefined || !canConfirm) {
      return
    }
    move.mutate(
      {
        sessions: ready,
        destinationId: destination.id,
        replaceNewer,
        quitApps: appsToQuit.length > 0,
        onProgress: setDone,
      },
      {
        onSuccess: (result) => {
          const notice = projectMoveToast(result, summary.skipped.length, destination.label)
          toast[notice.tone](notice.title, notice.description)
          onClose()
        },
      },
    )
  }

  // Once the sessions start moving they all go, so the dialog stays until
  // the last has, to say what happened.
  function handleClose() {
    if (!move.isPending) {
      onClose()
    }
  }

  return (
    <Dialog
      open
      title={title}
      description="They're archived here afterwards. Restore them here any time."
      onClose={handleClose}
      onSubmit={handleConfirm}
      foot={
        <>
          <Button variant="ghost" size="sm" trailingKbd={<Kbd>⎋</Kbd>} disabled={move.isPending} onClick={handleClose}>
            Cancel
          </Button>
          <PrimaryAction
            disabled={!canConfirm}
            label={
              move.isPending
                ? `Moving ${Math.min(done + 1, ready.length)} of ${ready.length}…`
                : moveLabel(appsToQuit, ready.length)
            }
            blocker={null}
            onConfirm={handleConfirm}
          />
        </>
      }
    >
      {plansQuery.isError ? (
        <FailureNotice failure={plansQuery.error} />
      ) : summary === undefined ? (
        <p className="text-body text-muted">Working out what moves…</p>
      ) : (
        <SummaryDetails
          summary={summary}
          replaceNewer={replaceNewer}
          destinationLabel={destination.label}
          onReplaceNewerChange={setReplaceNewer}
        />
      )}
    </Dialog>
  )
}

/**
 * The confirm button's label: how many move, and the apps that quit first.
 * Two apps to quit read as "both", as on the single move.
 */
function moveLabel(appsToQuit: ReadonlyArray<AppToQuit>, count: number) {
  const moveCount = `move ${count}`
  if (appsToQuit.length === 0) {
    return `Move ${count}`
  }
  if (appsToQuit.length === 1) {
    return `Quit ${appsToQuit[0].label} and ${moveCount}`
  }
  return `Quit both and ${moveCount}`
}

/**
 * What the move would do: how many move and stay, the apps that quit first,
 * the choice to replace newer copies when there are any, and the sessions
 * that stay with why.
 */
function SummaryDetails({ summary, replaceNewer, destinationLabel, onReplaceNewerChange }: SummaryDetailsProps) {
  const { ready, skipped, newerCount, appsToQuit } = summary
  return (
    <div className="flex flex-col gap-2">
      <p className="text-body text-ink-soft">
        {ready.length === 0
          ? 'None of these sessions can move right now.'
          : `${sessionCount(ready.length)} move to ${destinationLabel}${skipped.length === 0 ? '' : `, ${skipped.length} stay here`}.`}
      </p>
      {appsToQuit.length === 0 ? null : (
        <p className="text-meta text-muted-strong">
          {appsToQuit.map((app) => app.label).join(' and ')} quit first. Open them again afterwards.
        </p>
      )}
      {newerCount === 0 ? null : (
        <label className="flex cursor-pointer items-start gap-2 text-body text-ink-soft">
          <input
            checked={replaceNewer}
            type="checkbox"
            onChange={(event) => onReplaceNewerChange(event.target.checked)}
            className="mt-[3px] h-4 w-4 cursor-pointer accent-mint"
          />
          <span>
            Replace newer copies
            <span className="block text-meta text-muted">
              {destinationLabel} used {newerCount === 1 ? 'one of these' : `${newerCount} of these`} more recently. Its
              copies are backed up first.
            </span>
          </span>
        </label>
      )}
      {skipped.length === 0 ? null : (
        <details className="text-meta text-muted-strong">
          <summary className="cursor-pointer">Staying here</summary>
          <ul className="mt-1 flex max-h-40 flex-col gap-0.5 overflow-y-auto">
            {skipped.map(({ session, reason }) => (
              <li key={session.id} className="flex justify-between gap-3">
                <span className="min-w-0 truncate">{session.title ?? untitledSessionLabel}</span>
                <span className="shrink-0 text-right">{reason}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  )
}
