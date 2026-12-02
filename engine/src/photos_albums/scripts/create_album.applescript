-- argv: base name. Replies: album id, linefeed, the name given.
on run argv
	set baseName to item 1 of argv
	with timeout of 300 seconds
		tell application id "com.apple.Photos"
			set takenNames to name of every album
			set albumName to baseName
			set counter to 1
			repeat while takenNames contains albumName
				set counter to counter + 1
				set albumName to baseName & " (" & counter & ")"
			end repeat
			set theAlbum to make new album named albumName
			return (id of theAlbum) & linefeed & albumName
		end tell
	end timeout
end run
