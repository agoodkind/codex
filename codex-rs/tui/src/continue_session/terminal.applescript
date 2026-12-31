on run argv
    set launchCommand to item 1 of argv
    tell application "Terminal"
        do script launchCommand
        activate
    end tell
end run
