;; Thruster: a ship's engine, shaped live by how hard it thrusts.
;;
;;     cordial play --tui tools/sound/thruster.scm
;;     cordial render tools/sound/thruster.scm --bars 8 --wav thruster.wav
;;
;; It follows `thrust`, from 0 to 1, as the game's thruster node does: rising
;; over 150 ms and falling over 180 ms, so bursts swell and fade instead of
;; clicking. Two layers share the range:
;;
;; - the hiss, of gas leaving a tank: white noise through a band high up,
;;   loudest at light thrust and thinning out as the burn takes over; the more
;;   thrust, the lower and wider the band, so it opens from a fine jet into a
;;   rush;
;; - the swoosh, of the burn: pink and brown noise under a lowpass that opens
;;   with the thrust, through a soft comb whose pitch sways slowly and
;;   differently in each ear, so it swirls gently across the stereo, with a
;;   rumble under it. It comes in late, so a touch of thrust is all hiss and
;;   full burn is mostly swoosh.
;;
;; Nothing in it moves faster than the thrust does, so a steady thrust is a
;; steady sound.
;;
;; `source` picks what moves the thrust: the `thrust` slider, or `bursts`, a
;; demo of taps, a held half burn and a full burn, which a render plays.

(require-builtin cordial)

;; A bar is 2 s, a step an eighth of a second.
(bpm 120)

;; Thrust

(define slider (param 'thrust 0 1 #:default 0.3))

;; Taps at a quarter, a held half burn, a full burn, a ramp up and silence.
(define bursts
  (retime (steps "0.25 0 0.25 0 0.3 0 0 0  0.5 0.5 0.5 0.5 0.5 0.5 0 0
                  1 1 1 1 1 1 1 1  1 1 1 1 0 0 0 0
                  0.1 0.2 0.3 0.4 0.5 0.6 0.7 0.8  0.9 1 1 1 0 0 0 0
                  0.15 0.15 0.15 0.15 0.15 0.15 0.15 0.15  0 0 0 0 0 0 0 0")
          4))

(define target (param 'source `((bursts ,bursts) (slider ,slider)) #:default 'bursts))

;; The thrust as the sound follows it: 150 ms up, 180 ms down (the game rises in 60 ms).
(define thrust (scope (smooth target 0.15 0.18 #:curve 1) 'thrust))

;; Hiss
;; A broad band that falls from 4.5 kHz to 2 kHz and widens as the thrust grows.

(define hiss-centre (emap thrust 4500 2000))

(define (hiss-ear)
  (svf (noise 'white) 'band hiss-centre (umap thrust 1.2 0.6)))

(define hiss
  (-> (channels (hiss-ear) (hiss-ear))
      (svf 'high 900)
      (width 0.6)
      ;; Loudest around a third of the way up, still there at full burn.
      (mul (mul (expt thrust 0.6) (sub 1 (mul 0.85 thrust))))
      (mul 0.8)))

;; Swoosh
;; The lowpass opens from 150 Hz to 1.6 kHz; the comb rises from 70 Hz to 130 Hz
;; with the thrust, swayed gently by a slow LFO an ear.

(define (swoosh-ear rate offset)
  (let* ([body (add (noise 'pink) (noise 'brown))]
         [sway (mul 0.12 (sub (lfo 'sine rate #:offset offset) 0.5))]
         [comb-pitch (mul (umap thrust 70 130) (add 1 sway))]
         [lowpassed (svf body 'low (emap thrust 150 1600) 0.8)])
    (add (mul 0.55 lowpassed)
         (mul 0.12 (comb lowpassed comb-pitch 0.06)))))

(define rumble
  (-> (noise 'brown)
      (svf 'low 70)
      (mul 1.5)))

(define swoosh
  (-> (add (channels (swoosh-ear 0.11 0) (swoosh-ear 0.07 0.4))
           rumble)
      ;; Comes in late: hardly any at a touch of thrust.
      (mul (expt thrust 1.7))
      (mul 1.0)))

;; Out

(-> (add hiss swoosh)
    (svf 'high 30)
    (softclamp -0.95 0.95)
    (audio-out 'thruster))
