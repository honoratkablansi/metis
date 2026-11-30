package network.midnight.metis.ui

import java.time.DayOfWeek
import java.time.LocalDate
import java.time.LocalDateTime
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import java.time.temporal.TemporalAdjusters
import java.util.Locale

/** Dates and times as the Rust core writes them. */
object Dates {
    private val TIME_24: DateTimeFormatter = DateTimeFormatter.ofPattern("HH:mm")
    private val TIME_12: DateTimeFormatter = DateTimeFormatter.ofPattern("h:mm a", Locale.ENGLISH)
    private val SHORT: DateTimeFormatter = DateTimeFormatter.ofPattern("EEE d MMM", Locale.ENGLISH)
    private val SHORT_YEAR: DateTimeFormatter = DateTimeFormatter.ofPattern("EEE d MMM yyyy", Locale.ENGLISH)
    private val DAY_MONTH: DateTimeFormatter = DateTimeFormatter.ofPattern("MMM d", Locale.ENGLISH)

    fun today(): LocalDate = LocalDate.now()
    fun date(s: String?): LocalDate? = s?.takeIf { it.isNotBlank() }?.let { runCatching { LocalDate.parse(it) }.getOrNull() }
    fun time(s: String?): LocalTime? = s?.takeIf { it.isNotBlank() }?.let { runCatching { LocalTime.parse(it) }.getOrNull() }
    fun iso(d: LocalDate): String = d.toString()
    fun hhmm(t: LocalTime): String = t.format(TIME_24)

    fun formatTime(t: LocalTime, clock: String): String =
        if (clock == "H12") t.format(TIME_12).lowercase(Locale.ENGLISH) else t.format(TIME_24)

    /** "Today", "Tomorrow", "Yesterday", a weekday within a week, else "Mon 1 Dec". */
    fun relative(d: LocalDate, today: LocalDate = today()): String = when {
        d == today -> "Today"
        d == today.plusDays(1) -> "Tomorrow"
        d == today.minusDays(1) -> "Yesterday"
        d.isAfter(today) && d.isBefore(today.plusDays(7)) -> d.dayOfWeek.name.lowercase().replaceFirstChar { it.uppercase() }
        d.year == today.year -> d.format(SHORT)
        else -> d.format(SHORT_YEAR)
    }

    /** A task's due date, with its time if it has one. */
    fun due(due: String?, time: String?, clock: String): String? {
        val d = date(due) ?: return null
        val t = time(time)
        return if (t != null) "${relative(d)}, ${formatTime(t, clock)}" else relative(d)
    }

    fun dateTime(stamp: String, clock: String): String {
        val dt = runCatching { LocalDateTime.parse(stamp) }.getOrNull() ?: return stamp
        return "${relative(dt.toLocalDate())}, ${formatTime(dt.toLocalTime(), clock)}"
    }

    /** "Nov 16 – 22" or "Nov 30 – Dec 6". */
    fun weekRange(start: LocalDate): String {
        val end = start.plusDays(6)
        return if (start.month == end.month) "${start.format(DAY_MONTH)} – ${end.dayOfMonth}"
        else "${start.format(DAY_MONTH)} – ${end.format(DAY_MONTH)}"
    }

    fun nextWeekday(day: DayOfWeek, from: LocalDate = today()): LocalDate = from.with(TemporalAdjusters.next(day))
}

fun priorityLabel(p: Int): String = if (p in 1..3) "Priority $p" else "Priority 4: None"
