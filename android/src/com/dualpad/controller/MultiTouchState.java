package com.dualpad.controller;

import java.util.HashMap;
import java.util.HashSet;
import java.util.Map;
import java.util.Set;

/**
 * Reference-counted multi-finger button ownership state so releasing one finger
 * never clobbers another finger pressing the same control.
 */
public final class MultiTouchState {
    private final Map<Integer, Integer> pointerToControl = new HashMap<>();
    private final Map<Integer, Integer> controlRefCounts = new HashMap<>();
    private final Set<Integer> toggledControls = new HashSet<>();
    private final Map<Integer, Integer> pointerToDpadMask = new HashMap<>();

    public void pointerDownHold(int pointerId, int controlId) {
        releasePointer(pointerId);
        pointerToControl.put(pointerId, controlId);
        controlRefCounts.put(controlId, controlRefCounts.getOrDefault(controlId, 0) + 1);
    }

    public boolean pointerMoveHold(int pointerId, Integer newControlId) {
        Integer prev = pointerToControl.get(pointerId);
        if (prev == null && newControlId == null) return false;
        if (prev != null && prev.equals(newControlId)) return false;
        if (prev != null) {
            releasePointer(pointerId);
        }
        if (newControlId != null) {
            pointerToControl.put(pointerId, newControlId);
            controlRefCounts.put(newControlId, controlRefCounts.getOrDefault(newControlId, 0) + 1);
        }
        return true;
    }

    public boolean toggle(int controlId) {
        if (toggledControls.contains(controlId)) {
            toggledControls.remove(controlId);
            return false;
        }
        toggledControls.add(controlId);
        return true;
    }

    public boolean isToggledOn(int controlId) {
        return toggledControls.contains(controlId);
    }

    public boolean isHeld(int controlId) {
        return controlRefCounts.getOrDefault(controlId, 0) > 0;
    }

    public boolean isActive(int controlId, boolean toggleMode) {
        return toggleMode ? isToggledOn(controlId) : isHeld(controlId);
    }

    public boolean setPointerDpadMask(int pointerId, int mask) {
        Integer prev = pointerToDpadMask.put(pointerId, mask);
        return prev == null || prev != mask;
    }

    public int combinedDpadMask() {
        int out = 0;
        for (int mask : pointerToDpadMask.values()) {
            out |= mask;
        }
        return out;
    }

    public boolean hasDpadPointer(int pointerId) {
        return pointerToDpadMask.containsKey(pointerId);
    }

    public boolean releasePointer(int pointerId) {
        boolean changed = pointerToDpadMask.remove(pointerId) != null;
        Integer cid = pointerToControl.remove(pointerId);
        if (cid != null) {
            int next = controlRefCounts.getOrDefault(cid, 0) - 1;
            if (next <= 0) {
                controlRefCounts.remove(cid);
            } else {
                controlRefCounts.put(cid, next);
            }
            changed = true;
        }
        return changed;
    }

    public void resetHoldsAndDpad() {
        pointerToControl.clear();
        controlRefCounts.clear();
        pointerToDpadMask.clear();
    }

    public void resetAll() {
        resetHoldsAndDpad();
        toggledControls.clear();
    }
}
