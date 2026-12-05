# Synthetic JPEG fixture

red-16x16.jpg is a single red tile generated locally with FFmpeg using a lavfi color source, size 16x16, one frame and the MJPEG encoder. It contains no personal media. The regression test first verifies an exact copy, then restores one UTC date, reads EXIF back, checks the separate derived hash and confirms that the source and copied original remain byte-identical.
