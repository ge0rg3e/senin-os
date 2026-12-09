#include "artwork.h"

void rounded_rectangle(cairo_t *cr, double x, double y, double width, double height, double radius)
{
    cairo_new_sub_path(cr);
    cairo_arc(cr, x + width - radius, y + radius, radius, -G_PI_2, 0);
    cairo_arc(cr, x + width - radius, y + height - radius, radius, 0, G_PI_2);
    cairo_arc(cr, x + radius, y + height - radius, radius, G_PI_2, G_PI);
    cairo_arc(cr, x + radius, y + radius, radius, G_PI, 3 * G_PI_2);
    cairo_close_path(cr);
}

static gboolean paint_emblem(GtkWidget *widget, GdkEventExpose *event, GdkPixbuf *logo)
{
    (void)event;
    GtkAllocation area;
    gtk_widget_get_allocation(widget, &area);
    double size = MIN(area.width, area.height);
    cairo_t *cr = gdk_cairo_create(gtk_widget_get_window(widget));
    cairo_translate(cr, (area.width - size) / 2, (area.height - size) / 2);
    cairo_scale(cr, size / 160, size / 160);

    rounded_rectangle(cr, 2, 2, 156, 156, 39);
    cairo_pattern_t *glow = cairo_pattern_create_linear(12, 0, 153, 164);
    cairo_pattern_add_color_stop_rgb(glow, 0, 0.55, 0.46, 0.89);
    cairo_pattern_add_color_stop_rgb(glow, 0.52, 0.31, 0.25, 0.62);
    cairo_pattern_add_color_stop_rgb(glow, 1, 0.12, 0.11, 0.30);
    cairo_set_source(cr, glow);
    cairo_fill_preserve(cr);
    cairo_pattern_destroy(glow);
    cairo_set_line_width(cr, 1);
    cairo_set_source_rgba(cr, 0.85, 0.80, 1, 0.6);
    cairo_stroke_preserve(cr);
    cairo_clip(cr);

    cairo_set_source_rgba(cr, 0.82, 0.76, 1, 0.20);
    cairo_arc(cr, 125, 134, 65, 0, 2 * G_PI);
    cairo_stroke(cr);
    cairo_arc(cr, 125, 134, 94, 0, 2 * G_PI);
    cairo_stroke(cr);
    gdk_cairo_set_source_pixbuf(cr, logo, 33, 33);
    cairo_paint(cr);
    cairo_destroy(cr);
    return TRUE;
}

GtkWidget *senin_emblem(int size)
{
    GtkWidget *art = gtk_drawing_area_new();
    gtk_widget_set_size_request(art, size, size);
    GdkPixbuf *logo = gdk_pixbuf_new_from_file_at_scale(
        "/usr/share/graphics/senin-symbol.png", 94, 94, TRUE, NULL);
    if (logo != NULL)
        g_signal_connect_object(art, "expose-event", G_CALLBACK(paint_emblem), logo, 0);
    g_object_set_data_full(G_OBJECT(art), "senin-symbol", logo, g_object_unref);
    return art;
}
