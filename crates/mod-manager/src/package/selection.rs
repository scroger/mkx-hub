use super::*;

/// Validate the entire saved dependency graph before modifying the game.
/// A selection can originate from sorted UI rows rather than install order.
pub fn activation_order(lib: &Path, ids: &[String]) -> io::Result<Vec<String>> {
    if ids.len() > MAX_PACKAGES {
        return Err(invalid());
    }
    let mut keys = BTreeSet::new();
    let mut documents = BTreeMap::new();
    for id in ids.iter().filter(|id| is_package(id)) {
        let doc = Document::from_dir(&folder(lib, "library", id)?, id)?;
        if !keys.insert(doc.slug.clone()) {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                "saved-set-changed",
            ));
        }
        documents.insert(id.as_str(), doc);
    }
    let mut remaining = ids.iter().collect::<Vec<_>>();
    let mut complete = BTreeSet::new();
    let mut result = Vec::new();
    while !remaining.is_empty() {
        let index = remaining
            .iter()
            .position(|id| {
                documents.get(id.as_str()).is_none_or(|d| {
                    d.requires.iter().all(|need| {
                        complete.contains(need)
                            || (known_plugin(need).is_some() && !ids.contains(need))
                    })
                })
            })
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "saved-set-changed"))?;
        let id = remaining.remove(index);
        if let Some(doc) = documents.get(id.as_str()) {
            if known_plugin(&doc.slug).is_none() {
                complete.insert(doc.slug.clone());
            }
        } else if known_plugin(id).is_some() {
            complete.insert(id.clone());
        }
        result.push(id.clone());
    }
    Ok(result)
}
