//! What the Settings page is told about the changes it asked for. Each does the change and answers with
//! `success`, true only when all of it was done and saved, and else an `error` that says what was not.

use serde_json::{json, Value};
use tracing::warn;

use crate::import::converter::ImportWorkspace;
use crate::state::{AppState, HiWaveExport};

/// `count` of `thing`, with its plural.
fn counted(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

/// Import a backup file's text.
pub(crate) fn import_backup(state: &mut AppState, data: &str, replace: bool) -> Value {
    let kind = "import_data_result";
    let result = serde_json::from_str::<HiWaveExport>(data)
        .map_err(|e| format!("Not a HiWave backup file: {e}"))
        .and_then(|backup| state.import_data(&backup, replace).map_err(|e| e.to_string()));
    match result {
        Err(error) => json!({ "type": kind, "success": false, "error": error }),
        Ok(done) => {
            let imported = json!({
                "type": kind,
                "success": done.success,
                "workspaces_created": done.workspaces_created,
                "tabs_created": done.tabs_created,
            });
            let first = match done.errors.as_slice() {
                [] => return imported,
                [only] => only.clone(),
                [first, rest @ ..] => format!("{first} (and {} more)", counted(rest.len(), "problem")),
            };
            for error in &done.errors {
                warn!("Import: {error}");
            }
            let mut answer = imported;
            answer["error"] = json!(format!(
                "Imported {} and {}, but not everything: {first}",
                counted(done.workspaces_created, "workspace"),
                counted(done.tabs_created, "tab"),
            ));
            answer
        }
    }
}

/// Open a browser's bookmarks as workspaces of tabs.
pub(crate) fn import_bookmarks(state: &mut AppState, workspaces: &[ImportWorkspace]) -> Value {
    let (mut created, mut tabs, mut unreadable) = (0, 0, 0);
    for import in workspaces {
        let workspace_id = state.shell.create_workspace(import.name.clone());
        created += 1;
        for tab in &import.tabs {
            let Ok(url) = url::Url::parse(&tab.url) else {
                unreadable += 1;
                continue;
            };
            let tab = hiwave_core::types::TabInfo {
                id: hiwave_core::types::TabId::new(),
                url,
                title: Some(tab.title.clone()),
                favicon: None,
                workspace_id,
                suspended: false,
                loading: false,
                locked: false,
                last_visited: None,
            };
            match state.shell.create_tab(tab) {
                Ok(_) => tabs += 1,
                Err(_) => unreadable += 1,
            }
        }
    }
    let mut answer = json!({
        "type": "import_result",
        "success": true,
        "stats": { "workspaces_created": created, "tabs_created": tabs },
    });
    let imported = format!("Imported {} with {}", counted(created, "workspace"), counted(tabs, "tab"));
    let problem = match state.save_workspace_state() {
        Err(e) => {
            warn!("Failed to save state after import: {e}");
            Some(format!("{imported}, but they could not be saved and will be gone when HiWave closes: {e}"))
        }
        Ok(()) if unreadable > 0 => Some(format!("{imported}. {} had no address HiWave can open", counted(unreadable, "bookmark"))),
        Ok(()) if tabs == 0 => Some("No bookmarks found to import".to_string()),
        Ok(()) => None,
    };
    if let Some(problem) = problem {
        answer["success"] = json!(false);
        answer["error"] = json!(problem);
    }
    answer
}

/// Put cellar item `id` back on its shelf.
pub(crate) fn restore_from_cellar(state: &mut AppState, id: &str) -> Value {
    let kind = "cellar_restore_result";
    if state.restore_from_cellar(id).is_none() {
        return json!({ "type": kind, "success": false, "error": "That item is no longer in the cellar" });
    }
    match state.save_workspace_state() {
        Ok(()) => json!({ "type": kind, "success": true }),
        Err(e) => {
            warn!("The restored cellar item was not saved: {e}");
            json!({ "type": kind, "success": false,
                "error": format!("The item is on the shelf, but this could not be saved: {e}") })
        }
    }
}

#[cfg(test)]
#[path = "settings_replies_tests.rs"]
mod tests;
