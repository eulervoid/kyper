;; Cannon: the ship's rail gun, a laser zap with a burst of shaped noise.
;;
;;     cordial play tools/sound/cannon.scm
;;     cordial render tools/sound/cannon.scm --bars 4 --wav cannon.wav
;;
;; A shot is two parts, all over in about an eighth of a second, so the gun's
;; fastest fire (a shot every 0.125 s, its cooldown of 8 ticks at 64 Hz) stays
;; a string of shots rather than a smear:
;;
;; - the zap: a triangle diving five and a half octaves, from about 2.5 kHz to
;;   the low bass, still falling as it fades, so it never lands on a note, with
;;   an inharmonic partial riding along that keeps it from sounding like an
;;   instrument;
;; - the crack: white noise through a wide band that dives with the zap, so the
;;   noise is shaped by the same sweep, and a softer, darker puff of it after.
;;
;; Each shot starts a little higher or lower at random, so held fire doesn't
;; sound like a machine. A short, small room puts it in a space.
;;
;; The demo: a bar of single shots on the beats, then a bar holding the trigger
;; for half of it, at the gun's fastest rate.

(require-builtin cordial)

;; A step is 0.125 s: the gun's fastest fire.
(bpm 120)

(define fire
  (-> (gate "1 0 0 0 1 0 0 0 1 0 0 0 1 0 0 0  1 1 1 1 1 1 1 1 0 0 0 0 0 0 0 0" 0.001)
      (scope 'gate)))

;; The bottom of the dive, F#1 (46 Hz): the shot has faded before it gets there.
(define bottom 55)

;; The dive, in semitones above `bottom`: down from `start` in 130 ms, bending
;; a little, so it falls fastest at first, the whole way through the shot.
(define dive (mul 12 (ar fire 0.0001 0.8)))
(define pitch (note->hz (add bottom dive)))

(define modulator 
  (-> (osc 'sine pitch) (mul (ar fire 0.0005 0.11))))

;; The zap: the triangle, and a sine at 1.41 times it, which fits no harmonic.
(define zap
  (-> (osc 'triangle pitch #:phase modulator)
      (mul (scope (ar fire 0.001 .2) 'env))
      (mul 0.25)))

;; The crack, and the puff after it
(define crack
  (-> (noise 'white)
      (svf 'band (mul 2 pitch) 0.6)
      (mul (perc fire 0.001 0.1)
      (mul 0.8))))

(define puff
  (-> (noise 'white)
      (svf 'low (umap (ar fire 0.001 0.8) 300 4200) 1)
      (mul (ar fire 0.001 0.5))
      (mul 0.35)))

(define shot
  (-> (add zap puff crack)
      (softclamp -0.9 0.9)))

(-> shot
    ; (svf 'high 40)
    (mul 0.8)
    (audio-out 'cannon))
