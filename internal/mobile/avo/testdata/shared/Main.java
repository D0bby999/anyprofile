package dev.anyprofile.sharedlab;

import android.app.Activity;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.Bundle;
import android.util.Log;
import android.view.MotionEvent;
import android.view.PixelCopy;
import android.view.View;

public final class Main extends Activity {
    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(new ProbeView());
    }

    final class ProbeView extends View {
        final String label = getPackageName().endsWith(".a") ? "A" : getPackageName().endsWith(".b") ? "B" : "C";
        final int color = label.equals("A") ? 0xff236db6 : label.equals("B") ? 0xffba5622 : 0xff21854e;
        final Paint paint = new Paint();
        final Bitmap sample = Bitmap.createBitmap(16, 16, Bitmap.Config.ARGB_8888);
        int frames, taps, x, y;
        boolean pending;

        ProbeView() {
            super(Main.this);
            paint.setColor(0xffffffff);
            paint.setTextSize(42);
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            if (event.getActionMasked() == MotionEvent.ACTION_DOWN) {
                taps++;
                x = Math.round(event.getRawX());
                y = Math.round(event.getRawY());
            }
            return true;
        }

        @Override protected void onDraw(Canvas canvas) {
            canvas.drawColor(color);
            canvas.drawText(label + " " + (++frames), 32, 120, paint);
            if (frames % 5 == 0 && !pending) {
                pending = true;
                post(() -> {
                    if (!isAttachedToWindow()) return;
                    PixelCopy.request(getWindow(), sample, result -> {
                        pending = false;
                        if (!isAttachedToWindow()) return;
                        boolean matched = result == PixelCopy.SUCCESS && sample.getPixel(8, 8) == color;
                        Log.i("SharedQA", label + " " + android.os.Process.myUid() + " "
                            + getDisplay().getDisplayId() + " " + frames + " " + taps + " "
                            + x + " " + y + " " + matched);
                    }, getHandler());
                });
            }
            postInvalidateDelayed(100);
        }
    }
}
