//! Which tasks each view shows, in what order and grouping. Mirrors the
//! desktop's `render_filter_body` / `render_project_body` (content.rs).

use chrono::{Datelike, Days, NaiveDate};
use metis_core::store::{Id, Item, Store, today};

use crate::{TaskGroup, fmt_date, task_record};

fn group(s: &Store, title: impl Into<String>, items: Vec<&Item>) -> TaskGroup {
    TaskGroup {
        title: title.into(),
        section_id: None,
        date: None,
        tasks: items.into_iter().map(|i| task_record(s, i)).collect(),
    }
}

fn by_time(items: &mut [&Item]) {
    items.sort_by_key(|i| (i.due, i.due_time.is_none(), i.due_time, i.child_order));
}

fn non_empty(groups: Vec<TaskGroup>) -> Vec<TaskGroup> {
    groups.into_iter().filter(|g| !g.tasks.is_empty()).collect()
}

/// "Mon 1 Dec", or "Tomorrow" / weekday name within a week.
pub(crate) fn day_title(d: NaiveDate, today: NaiveDate) -> String {
    if d == today {
        "Today".into()
    } else if d == today + Days::new(1) {
        "Tomorrow".into()
    } else if d > today && d < today + Days::new(7) {
        d.format("%A").to_string()
    } else if d.year() == today.year() {
        d.format("%a %-d %b").to_string()
    } else {
        d.format("%a %-d %b %Y").to_string()
    }
}

pub(crate) fn filter_view(s: &Store, view: &str) -> Vec<TaskGroup> {
    let today = today();
    let open = |i: &&Item| !i.checked;
    match view {
        "inbox" => project_view(s, s.inbox_id(), false),
        "today" => {
            let mut overdue: Vec<&Item> = s
                .items
                .iter()
                .filter(open)
                .filter(|i| i.due.is_some_and(|d| d < today))
                .collect();
            let mut due_today: Vec<&Item> = s
                .items
                .iter()
                .filter(open)
                .filter(|i| i.due == Some(today))
                .collect();
            by_time(&mut overdue);
            by_time(&mut due_today);
            let today_title = if overdue.is_empty() { "" } else { "Today" };
            non_empty(vec![
                group(s, "Overdue", overdue),
                group(s, today_title, due_today),
            ])
        }
        "scheduled" => {
            let mut upcoming: Vec<&Item> = s
                .items
                .iter()
                .filter(open)
                .filter(|i| i.due.is_some_and(|d| d > today))
                .collect();
            by_time(&mut upcoming);
            let mut out: Vec<TaskGroup> = Vec::new();
            for item in upcoming {
                let d = item.due.expect("filtered on due");
                let key = fmt_date(d);
                if out
                    .last()
                    .is_none_or(|g| g.date.as_deref() != Some(key.as_str()))
                {
                    out.push(TaskGroup {
                        title: day_title(d, today),
                        section_id: None,
                        date: Some(key),
                        tasks: Vec::new(),
                    });
                }
                out.last_mut()
                    .expect("pushed above")
                    .tasks
                    .push(task_record(s, item));
            }
            out
        }
        "pinboard" => {
            let mut items: Vec<&Item> = s.items.iter().filter(open).filter(|i| i.pinned).collect();
            items.sort_by_key(|i| (i.project_id, i.child_order));
            non_empty(vec![group(s, "", items)])
        }
        "completed" => {
            let mut items: Vec<&Item> = s.items.iter().filter(|i| i.checked).collect();
            items.sort_by(|a, b| b.completed_at.cmp(&a.completed_at));
            // Group by completion day, newest first.
            let mut out: Vec<TaskGroup> = Vec::new();
            for item in items {
                let d = item.completed_date();
                let key = d.map(fmt_date);
                if out.last().is_none_or(|g| g.date != key) {
                    out.push(TaskGroup {
                        title: d.map_or_else(|| "Earlier".into(), |d| completed_title(d, today)),
                        section_id: None,
                        date: key,
                        tasks: Vec::new(),
                    });
                }
                out.last_mut()
                    .expect("pushed above")
                    .tasks
                    .push(task_record(s, item));
            }
            out
        }
        "tomorrow" => {
            let d = today + Days::new(1);
            let mut items: Vec<&Item> = s
                .items
                .iter()
                .filter(open)
                .filter(|i| i.due == Some(d))
                .collect();
            by_time(&mut items);
            non_empty(vec![group(s, "", items)])
        }
        "anytime" => {
            let mut items: Vec<&Item> = s
                .items
                .iter()
                .filter(open)
                .filter(|i| i.due.is_none())
                .collect();
            items.sort_by_key(|i| (i.project_id, i.child_order));
            non_empty(vec![group(s, "", items)])
        }
        "unlabeled" => {
            let mut items: Vec<&Item> = s
                .items
                .iter()
                .filter(open)
                .filter(|i| i.labels.is_empty())
                .collect();
            items.sort_by_key(|i| (i.project_id, i.child_order));
            non_empty(vec![group(s, "", items)])
        }
        "all-items" => {
            let mut items: Vec<&Item> = s.items.iter().filter(open).collect();
            items.sort_by_key(|i| (i.project_id, i.child_order));
            non_empty(vec![group(s, "", items)])
        }
        _ => Vec::new(),
    }
}

fn completed_title(d: NaiveDate, today: NaiveDate) -> String {
    if d == today {
        "Today".into()
    } else if d + Days::new(1) == today {
        "Yesterday".into()
    } else if d.year() == today.year() {
        d.format("%a %-d %b").to_string()
    } else {
        d.format("%a %-d %b %Y").to_string()
    }
}

/// Root tasks of a project: unsectioned first, then each section in order.
/// Sections are listed even when empty, so they can be added to.
pub(crate) fn project_view(s: &Store, project: Id, include_checked: bool) -> Vec<TaskGroup> {
    let sorted = |section: Option<Id>| {
        let mut items = s.root_items(project, section, include_checked);
        // Open tasks first, each part in its own order.
        items.sort_by_key(|i| (i.checked, i.child_order));
        items
    };
    let mut out = vec![group(s, "", sorted(None))];
    let mut sections = s.sections_of(project);
    sections.sort_by_key(|sec| sec.section_order);
    for sec in sections {
        let mut g = group(s, sec.name.clone(), sorted(Some(sec.id)));
        g.section_id = Some(sec.id);
        out.push(g);
    }
    out
}

pub(crate) fn label_view(s: &Store, label: Id) -> Vec<TaskGroup> {
    let mut items: Vec<&Item> = s
        .items
        .iter()
        .filter(|i| !i.checked && i.labels.contains(&label))
        .collect();
    items.sort_by_key(|i| (i.due.is_none(), i.due, i.project_id, i.child_order));
    non_empty(vec![group(s, "", items)])
}

/// Tasks matching `query` (content, description, label names), open first.
pub(crate) fn search(s: &Store, query: &str) -> Vec<crate::TaskRecord> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let label_hits: Vec<Id> = s
        .labels
        .iter()
        .filter(|l| l.name.to_lowercase().contains(&q))
        .map(|l| l.id)
        .collect();
    let mut hits: Vec<&Item> = s
        .items
        .iter()
        .filter(|i| {
            i.content.to_lowercase().contains(&q)
                || i.description.to_lowercase().contains(&q)
                || i.labels.iter().any(|l| label_hits.contains(l))
        })
        .collect();
    hits.sort_by_key(|i| {
        (
            i.checked,
            !i.content.to_lowercase().starts_with(&q),
            i.due.is_none(),
            i.due,
        )
    });
    hits.into_iter()
        .take(100)
        .map(|i| task_record(s, i))
        .collect()
}
