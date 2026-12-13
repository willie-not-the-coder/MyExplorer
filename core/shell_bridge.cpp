// Reject no-op move into the exact same parent directory (Copy is allowed -> creates "- Copy").
        // Allow same-folder moves (dragging within same directory).  Reject only when the
        // source and destination are truly identical paths (genuine no-op), which is already
        // caught by the earlier checks above (lines 1178, 1182-1184).
        if (is_move) {
            // Only reject if src and dst are the exact same normalized path — a genuine
            // no-op that the earlier checks should already have caught.
            if (_wcsicmp(src.c_str(), dst.c_str()) == 0) return false;
        }