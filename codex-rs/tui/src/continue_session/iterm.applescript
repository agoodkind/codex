on run argv
    set launchCommand to item 1 of argv
    set sourceID to item 2 of argv
    tell application "iTerm2"
        repeat with origin in windows
            repeat with candidate in tabs of origin
                repeat with pane in sessions of candidate
                    if sourceID ends with (":" & (unique id of pane)) then
                        tell origin to create tab with default profile command launchCommand
                        return
                    end if
                end repeat
            end repeat
        end repeat
        create window with default profile command launchCommand
    end tell
end run
