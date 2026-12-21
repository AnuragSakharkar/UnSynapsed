# Spatial audio data

Bill Gardner and Keith Martin, [HRTF Measurements of a KEMAR Dummy-Head Microphone](https://sound.media.mit.edu/resources/KEMAR.html), MIT Media Laboratory, 1994.

The measurements are copyright 1994 MIT Media Laboratory. MIT provides the data for unrestricted use with attribution to the authors for research and commercial applications. The code license in the repository applies to the implementation.

`kemar-diffuse.pcm` contains only the 0° and 40° measurements from MIT’s [diffuse-field equalized archive](https://sound.media.mit.edu/resources/KEMAR/diffuse.zip). Each direction holds 128 stereo samples at 44,100 Hz, signed 16-bit little-endian, left channel first. The two elevation groups contain 37 and 29 directions ordered by increasing azimuth. UnSynapsed mirrors these measurements about the centre line for the opposite side.

To reproduce the file, concatenate the WAV data chunks in `elev0` then `elev40`, sorting the filenames within each directory. The result is 33,792 bytes with SHA-256 `225b7b566acc5e9f661c8700fa19258bf3f4e8fee2d052e65904a2a46c1f0cc8`.
