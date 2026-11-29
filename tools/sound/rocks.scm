;; Rocks: a shot striking an asteroid, and two asteroids knocking together.
;;
;;     cordial play tools/sound/rocks.scm
;;     cordial render tools/sound/rocks.scm --bars 2 --stems rocks/
;;
;; Each output plays a hit every second, each a little different, so cutting the
;; first five seconds into one-second pieces gives five variations
;; (`assets/sounds/rocks/hit_00N.ogg` and `bump_00N.ogg`), each in mono and
;; turned up to peak at -3.5 dB. Downmix to a WAV first: encoding the stereo
;; render straight to mono Vorbis comes out ~3 dB hotter than it measures.
;;
;;     for n in 0 1 2 3 4; do
;;       ffmpeg -ss $n -t 1 -i rocks/rock-hit.wav \
;;         -af "pan=mono|c0=0.5*c0+0.5*c1,afade=t=out:st=0.85:d=0.15" -c:a pcm_f32le slice.wav
;;       ffmpeg -i slice.wav -af volumedetect -f null -    # max_volume: P dB
;;       ffmpeg -i slice.wav -af "volume=(-3.5 - P)dB" -c:a libvorbis -q:a 4 hit_00$n.ogg
;;     done
;;
;; - hit: a dry stony knock, a short crack of noise and a crumble of grit after
;;   it, as a chip breaks off;
;; - bump: a deep, dull thud of two heavy bodies, with gravel rattling off them.

(require-builtin cordial)

;; A step is a quarter of a second; a hit every four.
(bpm 60)

(define hits (gate "1 0 0 0 1 0 0 0 1 0 0 0 1 0 0 0" 0.05))

;; A fresh random value in [-1, 1] on each hit.
(define (per-hit) (sample-hold (noise 'white) hits))

;; Sparse clicks of grit: noise only where it pokes above `threshold`.
(define (grit threshold) (mul (noise 'white) (gt (noise 'white) threshold)))

(define hit
  (let* ([knock (-> (fm-drum hits (bmap (per-hit) 95 150)
                             #:ratio 1.37 #:index 2.5 #:feedback 0.25
                             #:sweep 1.5 #:bend 0.008 #:decay 0.22)
                    (mul 0.7))]
         [crack (-> (noise 'white)
                    (svf 'band (bmap (per-hit) 1400 2400) 1.1)
                    (mul (perc hits 0.0005 0.045))
                    (mul 0.9))]
         [crumble (-> (grit 0.93)
                      (svf 'band (bmap (per-hit) 700 1300) 0.9)
                      (mul (ar hits 0.02 0.35))
                      (mul 0.9))])
    (-> (add knock crack crumble)
        (softclamp -0.9 0.9))))

(define bump
  (let* ([thud (-> (fm-drum hits (bmap (per-hit) 38 55)
                            #:ratio 1.41 #:index 1.4 #:feedback 0.1
                            #:sweep 1.2 #:bend 0.02 #:decay 0.7)
                   (mul 0.9))]
         [scrape (-> (noise 'brown)
                     (svf 'low 450 0.8)
                     (mul (perc hits 0.002 0.35))
                     (mul 1.4))]
         [gravel (-> (grit 0.96)
                     (svf 'band (bmap (per-hit) 400 800) 0.8)
                     (mul (ar hits 0.05 0.6))
                     (mul 0.7))])
    (-> (add thud scrape gravel)
        (softclamp -0.9 0.9))))

(-> hit (mul 0.8) (audio-out 'rock-hit))
(-> bump (mul 0.8) (audio-out 'rock-bump))
