-- argv: album id, then asset UUIDs. Replies: the UUIDs that Photos does not know, one per line.
on run argv
	set albumId to item 1 of argv
	set requiredPrefix to "BurstHunter " & (character id 8211) & " "
	set foundItems to {}
	set unknownIds to {}
	with timeout of 300 seconds
		tell application id "com.apple.Photos"
			try
				set theAlbum to album id albumId
				set albumName to name of theAlbum
			on error errorText number errorNumber
				if errorNumber is -1728 then error "the album is gone" number 9002
				error errorText number errorNumber
			end try
			if albumName does not start with requiredPrefix then error "not a BurstHunter album" number 9001
			repeat with position from 2 to count of argv
				set assetId to item position of argv
				set foundOne to false
				repeat with candidate in {assetId & "/L0/001", assetId}
					try
						set theItem to media item id (contents of candidate)
						get id of theItem
						set foundOne to true
						exit repeat
					on error errorText number errorNumber
						if errorNumber is not -1728 then error errorText number errorNumber
					end try
				end repeat
				if foundOne then
					set end of foundItems to theItem
				else
					set end of unknownIds to assetId
				end if
			end repeat
			if (count of foundItems) > 0 then add foundItems to theAlbum
		end tell
	end timeout
	set AppleScript's text item delimiters to linefeed
	return unknownIds as text
end run
