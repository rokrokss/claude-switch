/**
 * How many distinct reasons a toast names before it counts the rest.
 */
const shownReasons = 3

/**
 * Each distinct one of `reasons` once, the first few of them with a count of
 * the rest: `Busy; Gone; Locked; +2 more`. `null` when there are none.
 */
export function distinctReasons(reasons: ReadonlyArray<string>): string | null {
  const distinct = [...new Set(reasons)]
  if (distinct.length === 0) {
    return null
  }
  const more = distinct.length - shownReasons
  return [...distinct.slice(0, shownReasons), ...(more > 0 ? [`+${more} more`] : [])].join('; ')
}
