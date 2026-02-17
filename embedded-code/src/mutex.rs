use core::{
    cell::UnsafeCell,
    hint::spin_loop,
    ops::{Deref, DerefMut},
    sync::atomic::AtomicBool,
};

pub struct MutexGuard<'a, T> {
    mutex: &'a Mutex<T>,
}

impl<'a, T> MutexGuard<'a, T> {
    fn new(mutex: &'a Mutex<T>) -> Self {
        Self { mutex }
    }
}

impl<'a, T> Drop for MutexGuard<'a, T> {
    fn drop(&mut self) {
        self.mutex
            .is_locked
            .store(false, core::sync::atomic::Ordering::SeqCst);
    }
}

impl<'a, T> Deref for MutexGuard<'a, T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        // SAFETY: This block of code is required to access the unsafe cell when holding the mutex guard.
        // Only one part of the program can hold a mutex guard at a time
        // The rust borrow checker will still enforce the appropiate rules for a singular concurrent unit
        return unsafe { &*self.mutex.data.get() };
    }
}

impl<'a, T> DerefMut for MutexGuard<'a, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // SAFETY: This block of code is required to modify the unsafe cell when holding the mutex guard.
        // Only one part of the program can hold a mutex guard at a time
        // The rust borrow checker will still enforce the appropiate rules for a singular concurrent unit
        return unsafe { &mut *self.mutex.data.get() };
    }
}

pub struct Mutex<T> {
    pub is_locked: AtomicBool,
    data: UnsafeCell<T>,
}

unsafe impl<T: Send> Send for Mutex<T> {}
unsafe impl<T: Sync> Sync for Mutex<T> {}

impl<T> Mutex<T> {
    // make a new mutex
    pub const fn new(data: T) -> Self {
        Self {
            is_locked: AtomicBool::new(false),
            data: UnsafeCell::new(data),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        // hprintln!("LOCKING...");
        while self
            .is_locked
            .compare_exchange_weak(
                false,
                true,
                core::sync::atomic::Ordering::Acquire,
                core::sync::atomic::Ordering::Relaxed,
            )
            .is_err()
        {
            // While it is locked, wait
            spin_loop();
        }
        // hprintln!("LOCKED");
        // Mutex is unlocked
        MutexGuard::new(self)
    }

    /// "locks" the mutex, and runs v as a critical section
    pub fn update<U>(&self, v: impl FnOnce(&mut T) -> U) -> U {
        let mut guard = self.lock();
        v(guard.deref_mut())
    }

    // SAFETY: This function is not a safe interface and can only be used in unsafe environments, for good reason.
    // This MUST only be used in the interrupt manager, and there must be no write or read going on at the moment.
    // To ensure this, read and write are ran in an interrupt-free critical section, meaning this function will not be called
    // whilst reading or writing.
    pub unsafe fn force_release(&self) {
        *self.is_locked.as_ptr() = false;
    }
}