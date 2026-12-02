-- argv: album id. Replies: "deleted", "gone" or "renamed". Removes an album only, never what is in it.
on run argv
	set albumId to item 1 of argv
	set requiredPrefix to "BurstHunter " & (character id 8211) & " "
	with timeout of 300 seconds
		tell application id "com.apple.Photos"
			try
				set theAlbum to album id albumId
				set albumName to name of theAlbum
			on error errorText number errorNumber
				if errorNumber is -1728 then return "gone"
				error errorText number errorNumber
			end try
			if albumName does not start with requiredPrefix then return "renamed"
			delete theAlbum
			return "deleted"
		end tell
	end timeout
end run
