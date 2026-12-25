<!-- section: Fixed -->
- Editor: deleting a file that is still open in the editor (a terminal `rm`, `git checkout`) now refreshes the diagnostics by itself, and so does restoring it with the same content. Before, the findings stayed on the deleted file, or stayed paused after the restore, until a manual refresh (#20452).
