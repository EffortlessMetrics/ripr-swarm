<!-- section: Fixed -->

- Editor: removing the extra folder from a two-folder workspace, or adding a folder back after the last one was removed, now analyzes the file that is already open. Before, the file showed an empty list (or "not analyzed yet") until the next save. When a folder change still leaves nothing to analyze, the open file now says so instead of showing an empty list in editors that receive pushed diagnostics (#21976).
