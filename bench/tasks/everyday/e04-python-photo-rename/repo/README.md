# Request

I have a folder of photos and want the filenames to sort by date taken. Make me rename_photos.py that I can run with the folder path. Rename .jpg and .jpeg files (case insensitive) to YYYY-MM-DD_HH-MM-SS with the original extension. Use the JPEG's EXIF DateTimeOriginal when it has one, otherwise use the file's modified time in local time. Leave other files alone. If two names would be the same, give the later one _2, _3 and so on without overwriting anything.
