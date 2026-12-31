on run argv
    set launchCommand to item 1 of argv
    set sourceID to item 2 of argv
    tell application "Ghostty"
        set cfg to new surface configuration
        set command of cfg to launchCommand
        if sourceID is not "" then
            repeat with origin in windows
                repeat with surface in terminals of origin
                    if id of surface is sourceID then
                        new tab in origin with configuration cfg
                        return
                    end if
                end repeat
            end repeat
        end if
        new window with configuration cfg
    end tell
end run
