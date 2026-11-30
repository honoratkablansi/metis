package network.midnight.metis

import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.priorityLabel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.time.LocalDate
import java.time.LocalTime

class DatesTest {
    private val today = LocalDate.of(2026, 11, 29) // a Sunday

    @Test
    fun relativeDays() {
        assertEquals("Today", Dates.relative(today, today))
        assertEquals("Tomorrow", Dates.relative(today.plusDays(1), today))
        assertEquals("Yesterday", Dates.relative(today.minusDays(1), today))
        assertEquals("Wednesday", Dates.relative(today.plusDays(3), today))
        assertEquals("Mon 14 Dec", Dates.relative(LocalDate.of(2026, 12, 14), today))
        assertEquals("Fri 1 Jan 2027", Dates.relative(LocalDate.of(2027, 1, 1), today))
    }

    @Test
    fun clockFormats() {
        assertEquals("09:05", Dates.formatTime(LocalTime.of(9, 5), "H24"))
        assertEquals("9:05 am", Dates.formatTime(LocalTime.of(9, 5), "H12"))
        assertEquals("12:30 pm", Dates.formatTime(LocalTime.of(12, 30), "H12"))
    }

    @Test
    fun parsesWhatTheCoreWrites() {
        assertEquals(LocalDate.of(2026, 3, 4), Dates.date("2026-03-04"))
        assertEquals(LocalTime.of(14, 15), Dates.time("14:15"))
        assertNull(Dates.date(""))
        assertNull(Dates.date("nope"))
        assertEquals("2026-03-04", Dates.iso(LocalDate.of(2026, 3, 4)))
        assertEquals("07:00", Dates.hhmm(LocalTime.of(7, 0)))
    }

    @Test
    fun weekRanges() {
        assertEquals("Nov 16 – 22", Dates.weekRange(LocalDate.of(2026, 11, 16)))
        assertEquals("Nov 30 – Dec 6", Dates.weekRange(LocalDate.of(2026, 11, 30)))
    }

    @Test
    fun priorities() {
        assertEquals("Priority 1", priorityLabel(1))
        assertEquals("Priority 4: None", priorityLabel(4))
    }
}
